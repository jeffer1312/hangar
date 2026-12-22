//! Captura agendada fora do envio e somente para a vida autorizada.
mod pending;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use hangar_api::chat::ChatKind;
use hangar_api::session::SessionRow;
use hangar_memory::{
    Error, project,
    settings::{self, Settings, SummaryMode},
    store::Store,
    summary::{self, Capture, CommitOutcome, Role},
};
use serde_json::{Value, json};

use super::{Scope, scope};
use crate::dictation::{self, rename_suggestion};
use crate::routes::AppState;
use crate::transcript::history;

pub(super) const DEFAULT_ANTHROPIC_MODEL: &str = "claude-haiku-5-5";
pub(super) const DEFAULT_OPENROUTER_MODEL: &str = "anthropic/claude-haiku-5.5";
pub(super) const DEFAULT_CLAUDE_ACCOUNT_MODEL: &str = "haiku";
pub(super) const DEFAULT_CODEX_ACCOUNT_MODEL: &str = "gpt-5.4-mini";

pub(super) struct AvailableApis {
    pub dream_api: bool,
    pub openrouter: bool,
    pub dictation: Option<(String, String)>,
    pub dictation_model: Option<String>,
    pub claude_harness: bool,
    pub codex_harness: bool,
}

impl AvailableApis {
    /// Diz se esta máquina atende o modo de resumo. O modo da API exige o mesmo destino que
    /// foi escolhido.
    pub(super) fn serves(&self, mode: &settings::SummaryMode, destination: Option<&str>) -> bool {
        match mode {
            settings::SummaryMode::Api => self
                .dictation
                .as_ref()
                .is_some_and(|(id, _)| Some(id.as_str()) == destination),
            settings::SummaryMode::DreamApi => self.dream_api,
            settings::SummaryMode::OpenRouter => self.openrouter,
            _ => true,
        }
    }

    /// Diz se a CLI do provedor está nesta máquina.
    pub(super) fn harness(&self, provider: &str) -> bool {
        match provider {
            "claude" => self.claude_harness,
            "codex" => self.codex_harness,
            _ => false,
        }
    }
}

fn destination(config: &dictation::model::OrganizationConfig) -> Option<(String, String)> {
    let endpoint = config.llm_base_url.trim().trim_end_matches('/');
    let model = config.llm_model.trim();
    if !endpoint.starts_with("https://") && !endpoint.starts_with("http://")
        || config.llm_api_key.trim().is_empty()
        || model.is_empty()
    {
        return None;
    }
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let id = hangar_core::ids::sha256_hex(format!("{endpoint}\0{model}").as_bytes());
    Some((
        id,
        format!("{host} · {}", hangar_dream::secrets::scrub(model)),
    ))
}

pub(super) async fn available_apis(st: &Arc<AppState>) -> AvailableApis {
    let dictation_cfg = dictation::routes::configuration(st).await.ok();
    let dictation = dictation_cfg.as_ref().and_then(destination);
    let dictation_model = dictation_cfg
        .as_ref()
        .map(|cfg| cfg.llm_model.trim().to_owned())
        .filter(|m| !m.is_empty());
    let state = st.clone();
    let (dream_api, openrouter, claude_harness, codex_harness) = tokio::task::spawn_blocking(move || {
        let claude_ok = state.accounts.claude_command().is_some()
            && state
                .accounts
                .claude_accounts()
                .is_ok_and(|list| !list.is_empty());
        let codex_ok = state.accounts.codex_command().is_some()
            && state
                .accounts
                .visible_codex_accounts()
                .is_ok_and(|list| !list.is_empty());
        (
            crate::dream::routes::anthropic_api_key(&state).is_some(),
            crate::api_keys::openrouter_key(&state).is_some(),
            claude_ok,
            codex_ok,
        )
    })
    .await
    .unwrap_or((false, false, false, false));
    AvailableApis {
        dream_api,
        openrouter,
        dictation,
        dictation_model,
        claude_harness,
        codex_harness,
    }
}

pub(super) fn default_summary_mode(apis: &AvailableApis) -> Option<SummaryMode> {
    if apis.dream_api {
        Some(SummaryMode::DreamApi)
    } else if apis.openrouter {
        Some(SummaryMode::OpenRouter)
    } else if apis.dictation.is_some() {
        Some(SummaryMode::Api)
    } else if apis.claude_harness {
        Some(SummaryMode::Harness {
            provider: "claude".into(),
        })
    } else if apis.codex_harness {
        Some(SummaryMode::Harness {
            provider: "codex".into(),
        })
    } else {
        None
    }
}

pub(super) fn effective_model(
    mode: &SummaryMode,
    configured: Option<&str>,
    dictation_model: Option<&str>,
) -> Option<String> {
    if let Some(custom) = configured.map(str::trim).filter(|m| !m.is_empty()) {
        return Some(custom.to_owned());
    }
    match mode {
        SummaryMode::Manual => None,
        SummaryMode::DreamApi => Some(DEFAULT_ANTHROPIC_MODEL.to_owned()),
        SummaryMode::OpenRouter => Some(DEFAULT_OPENROUTER_MODEL.to_owned()),
        SummaryMode::Api => dictation_model.map(str::to_owned),
        SummaryMode::Session => Some(DEFAULT_CLAUDE_ACCOUNT_MODEL.to_owned()),
        SummaryMode::Harness { provider } | SummaryMode::Account { provider, .. } => {
            Some(effective_harness_model(provider, None))
        }
    }
}

pub(super) fn effective_harness_model(provider: &str, configured: Option<&str>) -> String {
    if let Some(custom) = configured.map(str::trim).filter(|m| !m.is_empty()) {
        return custom.to_owned();
    }
    if provider == "codex" {
        DEFAULT_CODEX_ACCOUNT_MODEL.to_owned()
    } else {
        DEFAULT_CLAUDE_ACCOUNT_MODEL.to_owned()
    }
}

pub(super) fn model_options(dictation_model: Option<&str>, claude: Vec<Value>) -> Value {
    let api_options = dictation_model
        .map(|m| vec![json!({"id": m, "label": format!("{m} (padrão do Ditado)")})])
        .unwrap_or_default();
    json!({
        "dream_api": [
            {"id": "claude-haiku-5-5", "label": "Claude Haiku 5.5 (rápido e econômico)"},
            {"id": "claude-sonnet-5-5", "label": "Claude Sonnet 5.5 (equilíbrio)"},
            {"id": "claude-opus-5-5", "label": "Claude Opus 5.5 (máxima precisão)"},
            {"id": "claude-haiku-4-5-20251001", "label": "Claude Haiku 4.5"},
        ],
        "openrouter": [
            {"id": "anthropic/claude-haiku-5.5", "label": "Claude Haiku 5.5 (rápido e econômico)"},
            {"id": "anthropic/claude-sonnet-5.5", "label": "Claude Sonnet 5.5 (equilíbrio)"},
            {"id": "anthropic/claude-opus-5.5", "label": "Claude Opus 5.5 (máxima precisão)"},
            {"id": "google/gemini-3.8-flash", "label": "Gemini 3.8 Flash"},
            {"id": "openai/gpt-5.6-luna", "label": "GPT-5.6 Luna"},
            {"id": "anthropic/claude-haiku-4.5", "label": "Claude Haiku 4.5"},
        ],
        "claude": claude,
        "codex": [
            {"id": "gpt-5.4-mini", "label": "GPT-5.4 mini (rápido e econômico)"},
            {"id": "gpt-5.4", "label": "GPT-5.4"},
        ],
        "api": api_options,
    })
}

const TICK: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(600);
const TIMEOUT: Duration = Duration::from_secs(60);
/// Com esforço escolhido o modelo pensa antes de responder.
const EFFORT_TIMEOUT: Duration = Duration::from_secs(180);
/// A revisão do Sonho lê e responde muito mais que um resumo.
const DREAM_TIMEOUT: Duration = Duration::from_secs(600);

/// Modelo, esforço e prazo de uma chamada pela CLI de uma conta.
#[derive(Clone, Copy)]
struct HarnessChoice<'a> {
    model: Option<&'a str>,
    effort: Option<&'a str>,
    timeout: Duration,
}

impl<'a> HarnessChoice<'a> {
    fn summary(model: Option<&'a str>, effort: Option<&'a str>) -> Self {
        let timeout = if effort.is_some() { EFFORT_TIMEOUT } else { TIMEOUT };
        Self { model, effort, timeout }
    }

    /// O Sonho usa a escolha dele no Claude; noutro provedor, o modelo que já anota.
    fn dream(provider: &str, dream: &'a hangar_dream::config::Config, writer: Option<&'a str>) -> Self {
        let (model, effort) = if provider == "claude" {
            (Some(dream.model.as_str()), dream.effort.as_deref())
        } else {
            (writer, None)
        };
        Self { model, effort, timeout: DREAM_TIMEOUT }
    }
}

#[derive(PartialEq, Eq)]
struct Stamp {
    path: String,
    size: u64,
    modified: SystemTime,
    generation: u64,
    flush: bool,
}

// O encerramento e o ciclo periódico podem observar o mesmo lote.
static ACTIVE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);

struct Running(String);
impl Running {
    fn acquire(key: &str) -> Result<Self, Error> {
        let mut active = ACTIVE.lock().map_err(|_| Error::Unavailable)?;
        if !active.insert(key.to_owned()) {
            return Err(Error::Conflict);
        }
        Ok(Self(key.to_owned()))
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

fn active(settings: &Settings) -> bool {
    settings.enabled && settings.summary != SummaryMode::Manual && settings.capture_since > 0
}

// A vida só pode alimentar o projeto em que nasceu, mesmo que a origem Git mude depois.
fn origin_path(root: &Path, key: &str) -> Result<std::path::PathBuf, Error> {
    let directory = root.join("origins");
    let path = directory.join(hangar_core::ids::sha256_hex(key.as_bytes()));
    if directory.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

pub(crate) fn remember_project(dir: &Path, key: &str, cwd: &Path) {
    let Ok(state) = settings::read(dir) else {
        return;
    };
    if !active(&state) {
        return;
    }
    let recorded = settings::with_enabled(dir, state.generation, |root| {
        let path = origin_path(root, key)?;
        if !path.try_exists()? {
            let id = project::resolve(root, cwd)?;
            std::fs::create_dir_all(root.join("origins"))?;
            hangar_core::fs::atomic_write(&path, id.as_bytes())?;
        }
        Ok(())
    });
    // A sessão continua utilizável sem captura.
    if recorded.is_err() {
        tracing::warn!(
            code = "memory_capture_origin_missing",
            "captura indisponível para a nova conversa"
        );
    }
}

fn require_origin(root: &Path, key: &str, project: &str) -> Result<(), Error> {
    if std::fs::read(origin_path(root, key)?).as_deref().ok() != Some(project.as_bytes()) {
        return Err(Error::UnknownProject);
    }
    Ok(())
}

fn idle(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|elapsed| elapsed >= Duration::from_secs(600))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Melhor esforço enquanto o servidor ainda consegue provar a identidade da sessão.
pub(crate) async fn before_close(st: &Arc<AppState>, name: &str) {
    let Ok(current) = settings::read(&st.hangar_dir) else {
        return;
    };
    if !active(&current) {
        return;
    }
    let attempt = async {
        let Ok(Some((row, _))) = st.list.fresh_session(name).await else {
            return;
        };
        let search = st.search.clone();
        let Ok(internal) = tokio::task::spawn_blocking(move || search.internal_paths()).await
        else {
            return;
        };
        if row
            .jsonl
            .as_ref()
            .is_some_and(|path| !internal.contains(path))
        {
            if let Err(err) = pending::enqueue(st, &row, &current).await
                && !matches!(err, Error::Disabled | Error::UnknownProject)
            {
                tracing::warn!(
                    code = "memory_pending_unavailable",
                    "não foi possível reservar o resumo final"
                );
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), Box::pin(attempt)).await;
}

#[derive(Clone, PartialEq, Eq)]
struct Project {
    id: String,
    resumed: u64,
}

pub(crate) fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut seen: HashMap<String, Stamp> = HashMap::new();
        let mut retry: HashMap<String, Instant> = HashMap::new();
        loop {
            tokio::time::sleep(TICK).await;
            let Ok(settings) = settings::read(&st.hangar_dir) else {
                continue;
            };
            if !active(&settings) {
                seen.clear();
                retry.clear();
                continue;
            }
            let Ok(rows) = st.list.discover(None).await else {
                continue;
            };
            let search = st.search.clone();
            let Ok(internal) = tokio::task::spawn_blocking(move || search.internal_paths()).await
            else {
                continue;
            };
            pending::drain(&st, &settings, &mut retry).await;
            let now = SystemTime::now();
            seen.retain(|life, _| rows.iter().any(|r| r.lifecycle_id.as_ref() == Some(life)));
            retry.retain(|_, until| *until > Instant::now());
            for row in rows.iter() {
                let (Some(life), Some(path)) = (&row.lifecycle_id, &row.jsonl) else {
                    continue;
                };
                if internal.contains(path) || retry.contains_key(life) {
                    continue;
                }
                let Ok(metadata) = std::fs::metadata(path) else {
                    continue;
                };
                let Ok(modified) = metadata.modified() else {
                    continue;
                };
                // A descoberta crua ainda não tem os fatos de atividade da lista.
                let flush = row.asleep
                    || idle(modified, now)
                    || seen.get(life).is_some_and(|old| old.path != *path);
                let stamp = Stamp {
                    path: path.clone(),
                    size: metadata.len(),
                    modified,
                    generation: settings.generation,
                    flush,
                };
                if seen.get(life) == Some(&stamp) {
                    continue;
                }
                match process(&st, row, &settings, flush, None).await {
                    Ok(true) => {
                        seen.insert(life.clone(), stamp);
                    }
                    Ok(false) => {
                        seen.remove(life);
                    }
                    Err(Error::UnknownProject | Error::Disabled | Error::NotFound) => {}
                    Err(_) => {
                        retry.insert(life.clone(), Instant::now() + RETRY);
                    }
                }
            }
        }
    })
}

/// Resultado de uma leitura: terminou (`true` quando não há mais lote) ou achou antes um arquivo
/// anterior da vida com o fim por ler.
enum Step {
    Read(bool),
    Earlier(summary::Transcript),
}

/// Lê a vida; o fim de cada arquivo que ela seguiu antes (depois de um /clear ou troca de arquivo)
/// é resumido e revisto antes do atual, também depois de um reinício, porque a lista fica no disco.
async fn process(
    st: &Arc<AppState>,
    row: &SessionRow,
    settings: &Settings,
    flush: bool,
    pending: Option<&pending::Job>,
) -> Result<bool, Error> {
    // A lista anda a cada arquivo terminado; o teto só evita laço se ela parar de andar.
    for _ in 0..=summary::TRANSCRIPTS {
        match read(st, row, settings, flush, pending, None).await? {
            Step::Read(finished) => return Ok(finished),
            Step::Earlier(old) => {
                // Erro passageiro mantém o arquivo na lista para a próxima volta.
                if !matches!(read(st, row, settings, true, pending, Some(&old)).await?, Step::Read(true)) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(false)
}

/// Tira da lista o arquivo anterior cujo fim já foi lido.
async fn finish(st: &AppState, key: &str, path: &str) -> Result<(), Error> {
    let (directory, key, path) = (st.hangar_dir.clone(), key.to_owned(), path.to_owned());
    tokio::task::spawn_blocking(move || summary::finish_transcript(&directory, &key, &path))
        .await
        .map_err(|_| Error::Unavailable)?
}

/// Mais uma falha ao ler o fim do arquivo anterior; a última o tira da lista.
async fn give_up(st: &AppState, key: &str, path: &str) -> Result<(), Error> {
    let (directory, key, path) = (st.hangar_dir.clone(), key.to_owned(), path.to_owned());
    let dropped = tokio::task::spawn_blocking(move || summary::fail_transcript(&directory, &key, &path))
        .await
        .map_err(|_| Error::Unavailable)??;
    if dropped {
        tracing::warn!(
            attempts = summary::TRANSCRIPT_ATTEMPTS,
            "fim de um transcript anterior não pôde ser lido; a captura segue sem ele"
        );
    }
    Ok(())
}

// A leitura do transcript e a inferência rodam sem as travas da memória.
// Com `tail`, lê o fim de um arquivo anterior da vida, a partir da posição guardada.
async fn read(
    st: &Arc<AppState>,
    row: &SessionRow,
    settings: &Settings,
    flush: bool,
    pending: Option<&pending::Job>,
    tail: Option<&summary::Transcript>,
) -> Result<Step, Error> {
    if row.owner.is_some()
        || row.guest_kind.is_some()
        || row.orq_arbiter.is_some()
        || row.provider == "orq"
    {
        return Err(Error::UnknownProject);
    }
    let authorized = match pending {
        Some(job) => job.scope.clone(),
        None => scope(st, &row.name).await?,
    };
    if authorized.generation != settings.generation
        || row.jsonl.is_none()
        || row.jsonl != authorized.transcript
        || Some(&authorized.life) != row.lifecycle_id.as_ref()
        || row.cwd.as_deref().map(Path::new) != Some(authorized.cwd.as_path())
    {
        return Err(Error::UnknownProject);
    }
    // A transferência lê o histórico composto, não o arquivo anterior.
    if tail.is_some() && authorized.transfer.is_some() {
        return Ok(Step::Read(true));
    }
    let key = authorized.key.clone().ok_or(Error::UnknownProject)?;
    if let Some(job) = pending {
        job.check(st).await?;
    }
    let _in_flight = Running::acquire(&key)?;
    let dirs = st.list.env().dirs.as_ref().ok_or(Error::UnknownProject)?;
    let home = dirs.home.clone();
    let claude = dirs.claude.clone();
    let directory = st.hangar_dir.clone();
    let since = settings.capture_since;
    let closed_start = pending.map(|job| job.created);
    let mut initial = row.clone();
    initial.transfer_id.clone_from(&authorized.transfer);
    if let Some(old) = tail {
        initial.jsonl = Some(old.path.clone());
    }
    let reading = initial.jsonl.clone().ok_or(Error::UnknownProject)?;
    let conversation = crate::locate::session_key(&reading);
    let life_key = key.clone();
    match tail {
        None if authorized.transfer.is_none() => {
            let (directory, key, current) = (directory.clone(), key.clone(), reading.clone());
            let earlier =
                tokio::task::spawn_blocking(move || summary::earlier_transcript(&directory, &key, &current))
                    .await
                    .map_err(|_| Error::Unavailable)??;
            if let Some(old) = earlier {
                return Ok(Step::Earlier(old));
            }
        }
        // Arquivo anterior apagado não tem mais fim a ler.
        Some(old) if !Path::new(&old.path).try_exists().map_err(Error::from)? => {
            finish(st, &life_key, &old.path).await?;
            return Ok(Step::Read(true));
        }
        _ => {}
    }
    let earlier = tail.cloned();
    let gathered = tokio::task::spawn_blocking(move || {
        let created = match closed_start {
            Some(created) => created,
            None => creation(&home, &key, &initial.provider, since)?,
        };
        if summary::excluded(&directory, &format!("k:{key}")) {
            return Err(Error::UnknownProject);
        }
        // Sessões que já estavam abertas quando a captura foi ligada fixam a origem no primeiro contato.
        remember_project(&directory, &key, &authorized.cwd);
        let (project, batch, boundary, switched) = gather(
            &directory,
            &authorized,
            &key,
            &initial,
            &home,
            &claude,
            created,
            since,
            earlier.as_ref(),
        )?;
        Ok::<_, Error>((authorized, project, batch, flush || boundary, boundary, switched))
    })
    .await
    .map_err(|_| Error::Unavailable)?;
    let (authorized, project, batch, flush, boundary, switched) = match gathered {
        Ok(gathered) => gathered,
        Err(error) => {
            if let Some(old) = tail
                && !matches!(error, Error::UnknownProject | Error::Disabled | Error::NotFound)
            {
                give_up(st, &life_key, &old.path).await?;
            }
            return Err(error);
        }
    };
    revalidate(st, row, &authorized, pending).await?;
    // A conversa termina no fechamento, na compactação e no fim do arquivo anterior; a troca vista
    // só agora é tratada antes do lote.
    let closing = pending.is_some() || boundary || tail.is_some();
    let now = unix_now();
    let directory = st.hangar_dir.clone();
    let (authorized, project, batch, rejected, early) = tokio::task::spawn_blocking(move || {
        let (_, (rejected, early)) = in_scope(&directory, &authorized, Some(&project), |store| {
            batch.checkpoint(&directory)?;
            let rejected = batch.rejected(&directory)?;
            let commits = !rejected && matches!(batch.ready(flush), Ok(true));
            // Marca de atividade ilegível para aqui, antes de pagar um resumo que não teria como contar.
            if commits {
                batch.review_due(&directory, now, false)?;
            }
            // Depois de um /clear o resumo guardado ainda é o da conversa anterior, e o lote novo
            // vai substituí-lo; sem lote a gravar, o fim da conversa revisa o resumo que já existe.
            let early = if (switched || (closing && !commits))
                && batch.review_due(&directory, now, true)?
            {
                batch.review(store, false)?
            } else {
                None
            };
            Ok((rejected, early))
        })?;
        Ok::<_, Error>((authorized, project, batch, rejected, early))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if let Some(review) = early {
        durable(st, row, settings, &authorized, &project, pending, review, &conversation, now).await?;
    }
    // Cursor perdido no arquivo anterior (regravado sem o evento dele) também é falha de leitura.
    let ready = match (rejected, batch.ready(flush)) {
        (true, _) => false,
        (false, Ok(ready)) => ready,
        (false, Err(error)) => {
            if let Some(old) = tail {
                give_up(st, &life_key, &old.path).await?;
            }
            return Err(error);
        }
    };
    if !ready {
        if let Some(old) = tail {
            finish(st, &life_key, &old.path).await?;
        }
        return Ok(Step::Read(true));
    }
    let output = generate(
        st,
        row,
        settings,
        &authorized,
        &project,
        summary::PROMPT,
        &batch.input(),
        pending,
    )
    .await;
    revalidate(st, row, &authorized, pending).await?;
    let directory = st.hangar_dir.clone();
    let provider = row.provider.clone();
    let committed = conversation.clone();
    let (authorized, project, (finished, review)) = tokio::task::spawn_blocking(move || {
        let conversation = committed;
        let (_, outcome) = in_scope(&directory, &authorized, Some(&project), |store| {
            // A contagem vem antes do resumo: gravado o resumo, o cursor avança e o lote não volta
            // para ser contado se a contagem falhar.
            if output.is_ok() {
                batch.record_activity(&directory, now)?;
            }
            let (finished, saved) = match output
                .and_then(|text| batch.commit_outcome(store, &provider, &conversation, &text))
            {
                Ok(CommitOutcome::Saved) => (false, true),
                // O próximo ciclo segue depois do lote trivial em vez de oferecê-lo de novo.
                Ok(CommitOutcome::Skipped) => {
                    batch.skip(&directory, since, &provider, &conversation)?;
                    (false, false)
                }
                Err(Error::Invalid) => {
                    batch.reject(&directory)?;
                    (true, false)
                }
                Err(error) => return Err(error),
            };
            let review = if batch.review_due(&directory, now, closing)? {
                batch.review(store, saved)?
            } else {
                None
            };
            Ok((finished, review))
        })?;
        Ok::<_, Error>((authorized, project, outcome))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if let Some(review) = review {
        durable(st, row, settings, &authorized, &project, pending, review, &conversation, now).await?;
    }
    if finished && let Some(old) = tail {
        finish(st, &life_key, &old.path).await?;
    }
    Ok(Step::Read(finished))
}

/// Abre o lote e lê os eventos de `reading`. Com `tail`, `reading` é um arquivo anterior da vida
/// e a conversa seguida é a dele: a posição guardada vale se for dela, senão ele é lido do começo.
/// Sem `tail`, o arquivo atual entra na lista dos seguidos.
#[allow(clippy::too_many_arguments)]
fn gather(
    directory: &Path,
    authorized: &Scope,
    key: &str,
    reading: &SessionRow,
    home: &Path,
    claude: &Path,
    created: f64,
    since: u64,
    tail: Option<&summary::Transcript>,
) -> Result<(Project, Capture, bool, bool), Error> {
    let (project, mut batch) = in_scope(directory, authorized, None, |store| {
        Capture::begin(store, key, &reading.name)
    })?;
    let sid = match tail {
        Some(old) => old.sid.as_deref(),
        None => authorized.sid.as_deref(),
    };
    let mut switched = false;
    if authorized.transfer.is_none()
        && let Some(sid) = sid
    {
        switched = batch.follow_conversation(&reading.provider, sid);
    }
    if tail.is_none()
        && authorized.transfer.is_none()
        && let Some(path) = &reading.jsonl
    {
        let current = summary::Transcript {
            path: path.clone(),
            sid: authorized.sid.clone(),
            attempts: 0,
        };
        summary::follow_transcript(directory, key, current)?;
    }
    batch.resume_skipped(directory, since)?;
    let boundary = read_events(&mut batch, reading, home, claude, created, project.resumed)?;
    Ok((project, batch, boundary, switched))
}

/// Revisão durável: o que a sessão deixa de conhecimento sai daqui, nunca do lote da pausa.
/// Resposta recusada tem nova tentativa limitada; a última fecha a revisão para não pagar a mesma
/// chamada sem fim.
#[allow(clippy::too_many_arguments)]
async fn durable(
    st: &Arc<AppState>,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    pending: Option<&pending::Job>,
    review: summary::Review,
    conversation: &str,
    now: u64,
) -> Result<(), Error> {
    let output = generate(
        st,
        row,
        settings,
        authorized,
        project,
        summary::REVIEW_PROMPT,
        &review.input(),
        pending,
    )
    .await;
    revalidate(st, row, authorized, pending).await?;
    let directory = st.hangar_dir.clone();
    let provider = row.provider.clone();
    let conversation = conversation.to_owned();
    let (authorized, project) = (authorized.clone(), project.clone());
    let reason = if output.is_err() { "provider" } else { "reply" };
    let again = tokio::task::spawn_blocking(move || {
        in_scope(&directory, &authorized, Some(&project), |store| {
            match output.and_then(|text| review.commit(store, &provider, &conversation, &text)) {
                Ok(written) => {
                    for (skipped, count) in &written.skipped {
                        tracing::info!(
                            code = "memory_review_skipped",
                            reason = *skipped,
                            count = *count,
                            "entradas da revisão durável ficaram de fora"
                        );
                    }
                    review.done(&directory, now)?;
                    Ok(false)
                }
                Err(Error::Invalid) => {
                    let again = review.failed(&directory, now)?;
                    tracing::warn!(
                        code = "memory_review_invalid",
                        reason,
                        again,
                        "resposta da revisão durável recusada"
                    );
                    Ok(again)
                }
                Err(error) => Err(error),
            }
        })
        .map(|(_, again)| again)
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    // A nova tentativa sai pela espera de falha do ciclo, não na mesma volta.
    if again {
        return Err(Error::Unavailable);
    }
    Ok(())
}

fn in_scope<T>(
    dir: &Path,
    scope: &Scope,
    expected: Option<&Project>,
    action: impl FnOnce(&Store) -> Result<T, Error>,
) -> Result<(Project, T), Error> {
    settings::with_enabled(dir, scope.generation, |root| {
        let id = project::resolve(root, &scope.cwd)?;
        let project = Project {
            id: id.clone(),
            resumed: settings::resume_since(root, &id),
        };
        require_origin(
            root,
            scope.key.as_deref().ok_or(Error::UnknownProject)?,
            &id,
        )?;
        let private = settings::private_root(root)?;
        if private.is_symlink()
            || project.resumed == u64::MAX
            || expected.is_some_and(|previous| previous != &project)
            || id != scope.project
            || hangar_memory::privacy::excluded(dir, scope.identity())
        {
            return Err(Error::UnknownProject);
        }
        let store = project::open_store(root, &id, Some(&scope.cwd))?;
        let value = action(&store)?;
        Ok((project, value))
    })
}

fn creation(home: &Path, key: &str, provider: &str, since: u64) -> Result<f64, Error> {
    let spec = crate::session_open::record::read(home, key)?.ok_or(Error::UnknownProject)?;
    if spec.key != key
        || spec.provider.name() != provider
        || spec.read_only
        || !spec.created_at.is_finite()
    {
        return Err(Error::UnknownProject);
    }
    // Sessões já abertas entram a partir da ativação. O segundo dela é descartado inteiro porque
    // `capture_since` não guarda a fração e uma fala de antes da ativação cairia nele.
    Ok(spec.created_at.floor().max(since as f64 + 1.0))
}

async fn revalidate(
    st: &AppState,
    row: &SessionRow,
    authorized: &Scope,
    pending: Option<&pending::Job>,
) -> Result<(), Error> {
    if let Some(job) = pending {
        return job.check(st).await;
    }
    if scope(st, &row.name).await? != *authorized {
        return Err(Error::UnknownProject);
    }
    let (fresh, _) = st
        .list
        .fresh_session(&row.name)
        .await
        .map_err(|_| Error::Unavailable)?
        .ok_or(Error::UnknownProject)?;
    if !rename_suggestion::same_life(row, &fresh)
        || fresh.jsonl != row.jsonl
        || fresh.engine != row.engine
        || fresh.engine_account != row.engine_account
        || fresh.transfer_id != row.transfer_id
    {
        return Err(Error::UnknownProject);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn generate(
    st: &Arc<AppState>,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    prompt: &str,
    input: &str,
    pending: Option<&pending::Job>,
) -> Result<String, Error> {
    use crate::accounts::Provider;
    let _slot = rename_suggestion::BACKGROUND_LIGHT_SLOTS
        .try_acquire()
        .map_err(|_| Error::Unavailable)?;
    let config = dictation::routes::configuration(st)
        .await
        .map_err(|_| Error::Unavailable)?;
    let context = match &settings.summary {
        SummaryMode::Manual => return Err(Error::Disabled),
        SummaryMode::DreamApi | SummaryMode::OpenRouter | SummaryMode::Api => {
            let api_result = generate_via_api(
                st,
                row,
                settings,
                authorized,
                project,
                &config,
                prompt,
                input,
                pending,
            )
            .await;
            match api_result {
                Ok(text) => return Ok(text),
                Err(Error::Unavailable | Error::Disabled)
                    if settings.summary_fallback.is_some() =>
                {
                    let fb = settings.summary_fallback.as_ref().unwrap();
                    tracing::info!(
                        provider = fb.provider.as_str(),
                        "API de resumo indisponível; usando plano B local pela conta de maior folga"
                    );
                    return run_best_harness_account(
                        st,
                        row,
                        authorized,
                        project,
                        &config,
                        &fb.provider,
                        HarnessChoice::summary(fb.model.as_deref(), None),
                        prompt,
                        input,
                        pending,
                    )
                    .await;
                }
                Err(err) => return Err(err),
            }
        }
        SummaryMode::Harness { provider } => {
            return run_best_harness_account(
                st,
                row,
                authorized,
                project,
                &config,
                provider,
                HarnessChoice::summary(settings.summary_model.as_deref(), settings.summary_effort.as_deref()),
                prompt,
                input,
                pending,
            )
            .await;
        }
        SummaryMode::Session => {
            if !matches!(row.provider.as_str(), "claude" | "codex") || row.limited {
                return Err(Error::Unavailable);
            }
            let request = dictation::model::OrganizationRequest {
                session: Some(row.name.clone()),
                harness_allowed: true,
                ..Default::default()
            };
            dictation::context::for_row(st, row, &request).map_err(|_| Error::Unavailable)?
        }
        SummaryMode::Account { provider, account } => {
            let target = match provider.as_str() {
                "claude" => Provider::Claude,
                "codex" => Provider::Codex,
                _ => return Err(Error::Invalid),
            };
            if !hangar_core::ids::valid_config_name(account) {
                return Err(Error::Invalid);
            }
            let chosen = st
                .accounts
                .resolve(target, account)
                .map_err(|_| Error::Unavailable)?;
            dictation::context::account(provider, &chosen.home, &st.accounts.env)
                .map_err(|_| Error::Unavailable)?
        }
    };
    // O modelo do modo sessão sai da lista do Claude e não serve a uma sessão do Codex.
    let preferred = match &settings.summary {
        SummaryMode::Session if context.provider != "claude" => None,
        _ => settings.summary_model.as_deref(),
    };
    let choice = HarnessChoice::summary(preferred, settings.summary_effort.as_deref());
    // O catálogo pode aguardar uma vaga. A autorização precisa valer na hora do envio.
    let model = choose_harness_model(st, &config, &context, choice.model)
        .await
        .map_err(|_| Error::Unavailable)?;
    revalidate(st, row, authorized, pending).await?;
    if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed {
        return Err(Error::Disabled);
    }
    dictation::harness::run_prompt(st, &context, &model, choice.effort, prompt, input, choice.timeout)
        .await
        .map_err(provider_error)
}

#[allow(clippy::too_many_arguments)]
async fn generate_via_api(
    st: &Arc<AppState>,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    config: &dictation::model::OrganizationConfig,
    prompt: &str,
    input: &str,
    pending: Option<&pending::Job>,
) -> Result<String, Error> {
    match &settings.summary {
        SummaryMode::DreamApi => {
            let state = st.clone();
            let api_key = tokio::task::spawn_blocking(move || {
                crate::dream::routes::anthropic_api_key(&state)
            })
            .await
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::Disabled)?;
            revalidate(st, row, authorized, pending).await?;
            if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed
            {
                return Err(Error::Disabled);
            }
            let model = settings
                .summary_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or(DEFAULT_ANTHROPIC_MODEL);
            run_anthropic_messages(&api_key, model, prompt, input, TIMEOUT).await
        }
        SummaryMode::OpenRouter => {
            let state = st.clone();
            let api_key =
                tokio::task::spawn_blocking(move || crate::api_keys::openrouter_key(&state))
                    .await
                    .map_err(|_| Error::Unavailable)?
                    .ok_or(Error::Disabled)?;
            revalidate(st, row, authorized, pending).await?;
            if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed
            {
                return Err(Error::Disabled);
            }
            let model = settings
                .summary_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or(DEFAULT_OPENROUTER_MODEL);
            run_openrouter_chat(&api_key, model, prompt, input, TIMEOUT).await
        }
        SummaryMode::Api => {
            if settings.api_destination.is_none()
                || settings.api_destination != destination(config).map(|(id, _)| id)
            {
                return Err(Error::Disabled);
            }
            revalidate(st, row, authorized, pending).await?;
            if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed
            {
                return Err(Error::Disabled);
            }
            let mut api_cfg = config.clone();
            if let Some(custom) = settings
                .summary_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            {
                api_cfg.llm_model = custom.to_owned();
            }
            dictation::service::run_external_prompt(st, &api_cfg, prompt, input, TIMEOUT)
                .await
                .map_err(provider_error)
        }
        _ => Err(Error::Disabled),
    }
}

/// Ordena as contas do harness escolhido (`claude` ou `codex`) da maior folga de cota para a menor,
/// descartando contas esgotadas (>= 100%) e sem atrelar a uma única conta fixa.
pub(super) async fn ordered_harness_homes(
    st: &Arc<AppState>,
    provider: &str,
) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    // Conta lida como esgotada não volta pelo complemento das contas sem leitura.
    let mut exhausted_paths: Vec<std::path::PathBuf> = Vec::new();
    let now = crate::accounts::quotas::now();
    if let Ok(rows) = st.accounts.quotas(None, false, true).await {
        let prefix = format!("{provider}:");
        if provider == "claude" {
            let mut ranked: Vec<(
                Option<hangar_quota_priority::Priority>,
                bool,
                std::path::PathBuf,
            )> = Vec::new();
            for row in rows.as_array().into_iter().flatten() {
                if row["provedor"].as_str() != Some("claude")
                    || row["estado"].as_str() != Some("lida")
                {
                    continue;
                }
                let Some(raw_path) = row["id"].as_str().and_then(|id| id.strip_prefix(&prefix))
                else {
                    continue;
                };
                if raw_path.is_empty() {
                    continue;
                }
                if spent(row, now) {
                    exhausted_paths.push(std::path::PathBuf::from(raw_path));
                    continue;
                }
                let prio = hangar_quota_priority::claude_row_priority(row, now);
                ranked.push((prio, row["ativa"] == true, std::path::PathBuf::from(raw_path)));
            }
            ranked.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            for (_, _, path) in ranked {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        } else {
            let mut ranked: Vec<(f64, bool, std::path::PathBuf)> = Vec::new();
            for row in rows.as_array().into_iter().flatten() {
                if row["provedor"].as_str() != Some(provider)
                    || row["estado"].as_str() != Some("lida")
                {
                    continue;
                }
                let Some(raw_path) = row["id"].as_str().and_then(|id| id.strip_prefix(&prefix))
                else {
                    continue;
                };
                if raw_path.is_empty() {
                    continue;
                }
                if spent(row, now) {
                    exhausted_paths.push(std::path::PathBuf::from(raw_path));
                    continue;
                }
                let max_pct = row["janelas"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|j| j["por_modelo"] != true)
                    .filter_map(|j| j["pct"].as_f64())
                    .fold(0.0_f64, f64::max);
                ranked.push((
                    (100.0 - max_pct).max(0.0),
                    row["ativa"] == true,
                    std::path::PathBuf::from(raw_path),
                ));
            }
            ranked.sort_by(|a, b| {
                b.0.total_cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            for (_, _, path) in ranked {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
    }
    // Completa com contas válidas ainda sem leitura em cache para nunca ficar sem destino.
    let state = st.clone();
    let provider_owned = provider.to_owned();
    let fallback_homes = tokio::task::spawn_blocking(move || -> Vec<std::path::PathBuf> {
        if provider_owned == "claude" {
            state
                .accounts
                .claude_accounts()
                .unwrap_or_default()
                .into_iter()
                .map(|(_, a)| a.home)
                .collect()
        } else if provider_owned == "codex" {
            state
                .accounts
                .visible_codex_accounts()
                .unwrap_or_default()
                .into_iter()
                .map(|a| a.home)
                .collect()
        } else {
            Vec::new()
        }
    })
    .await
    .unwrap_or_default();
    for home in fallback_homes {
        if !paths.contains(&home) && !exhausted_paths.contains(&home) {
            paths.push(home);
        }
    }
    paths
}

// A leitura em cache de uma janela que já reiniciou não prova cota esgotada.
fn spent(row: &Value, now: f64) -> bool {
    row["janelas"].as_array().is_some_and(|windows| {
        windows.iter().any(|window| {
            window["por_modelo"] != true
                && window["pct"].as_f64().is_some_and(|pct| pct >= 100.0)
                && !window["reset_ts"]
                    .as_f64()
                    .is_some_and(|reset| reset > 0.0 && reset <= now)
        })
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_best_harness_account(
    st: &Arc<AppState>,
    row: &SessionRow,
    authorized: &Scope,
    project: &Project,
    config: &dictation::model::OrganizationConfig,
    provider: &str,
    choice: HarnessChoice<'_>,
    prompt: &str,
    input: &str,
    pending: Option<&pending::Job>,
) -> Result<String, Error> {
    if !matches!(provider, "claude" | "codex") {
        return Err(Error::Invalid);
    }
    let homes = ordered_harness_homes(st, provider).await;
    if homes.is_empty() {
        return Err(Error::Unavailable);
    }
    let mut last_err = Error::Unavailable;
    for home in homes.into_iter().take(3) {
        let Ok(context) = dictation::context::account(provider, &home, &st.accounts.env) else {
            continue;
        };
        let Ok(model) = choose_harness_model(st, config, &context, choice.model).await else {
            continue;
        };
        revalidate(st, row, authorized, pending).await?;
        if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed {
            return Err(Error::Disabled);
        }
        match dictation::harness::run_prompt(st, &context, &model, choice.effort, prompt, input, choice.timeout)
            .await
        {
            Ok(text) => return Ok(text),
            Err(code) => {
                last_err = provider_error(code);
                if matches!(
                    code,
                    "dictation_catalog_rate_limited"
                        | "dictation_account_busy"
                        | "dictation_organization_failed"
                        | "dictation_context_unavailable"
                ) {
                    continue;
                }
                return Err(last_err);
            }
        }
    }
    Err(last_err)
}

/// Executa um prompt (como a consolidação do Sonho) usando o mesmo provedor, modelo e plano B
/// configurados na Memória (`OpenRouter`, `DreamApi`, `Api` ou `Harness` por maior folga de cota). Quando quem
/// responde é o Claude pela CLI, valem o modelo e o esforço de `dream`.
/// Recebe a configuração que o chamador já leu, para o provedor sair da mesma leitura que decidiu
/// o pagador. Retorna `None` quando a Memória está em modo `Manual` ou `Session`.
pub(crate) async fn run_configured_prompt(
    st: &Arc<AppState>,
    settings: &Settings,
    dream: &hangar_dream::config::Config,
    system_prompt: &str,
    input: &str,
) -> Option<Result<String, Error>> {
    let config = match dictation::routes::configuration(st).await {
        Ok(cfg) => cfg,
        Err(_) => return Some(Err(Error::Unavailable)),
    };
    let primary = match &settings.summary {
        SummaryMode::Manual | SummaryMode::Session => return None,
        SummaryMode::DreamApi => {
            let state = st.clone();
            // Sem chave o plano B ainda roda: o resultado primário vira só a falha.
            match tokio::task::spawn_blocking(move || {
                crate::dream::routes::anthropic_api_key(&state)
            })
            .await
            {
                Ok(Some(api_key)) => {
                    let model = settings
                        .summary_model
                        .as_deref()
                        .map(str::trim)
                        .filter(|m| !m.is_empty())
                        .unwrap_or(DEFAULT_ANTHROPIC_MODEL);
                    run_anthropic_messages(&api_key, model, system_prompt, input, TIMEOUT).await
                }
                _ => Err(Error::Disabled),
            }
        }
        SummaryMode::OpenRouter => {
            let state = st.clone();
            match tokio::task::spawn_blocking(move || crate::api_keys::openrouter_key(&state)).await
            {
                Ok(Some(api_key)) => {
                    let model = settings
                        .summary_model
                        .as_deref()
                        .map(str::trim)
                        .filter(|m| !m.is_empty())
                        .unwrap_or(DEFAULT_OPENROUTER_MODEL);
                    run_openrouter_chat(&api_key, model, system_prompt, input, TIMEOUT).await
                }
                _ => Err(Error::Disabled),
            }
        }
        // Destino trocado não recebe o texto; o plano B local continua valendo.
        SummaryMode::Api
            if settings.api_destination.is_none()
                || settings.api_destination != destination(&config).map(|(id, _)| id) =>
        {
            Err(Error::Disabled)
        }
        SummaryMode::Api => {
            let mut api_cfg = config.clone();
            if let Some(custom) = settings
                .summary_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            {
                api_cfg.llm_model = custom.to_owned();
            }
            dictation::service::run_external_prompt(st, &api_cfg, system_prompt, input, TIMEOUT)
                .await
                .map_err(provider_error)
        }
        SummaryMode::Harness { provider } => {
            return Some(
                run_best_harness_prompt(
                    st,
                    &config,
                    provider,
                    HarnessChoice::dream(provider, dream, settings.summary_model.as_deref()),
                    system_prompt,
                    input,
                )
                .await,
            );
        }
        SummaryMode::Account { provider, account } => {
            let target = match provider.as_str() {
                "claude" => crate::accounts::Provider::Claude,
                "codex" => crate::accounts::Provider::Codex,
                _ => return Some(Err(Error::Invalid)),
            };
            let Ok(chosen) = st.accounts.resolve(target, account) else {
                return Some(Err(Error::Unavailable));
            };
            let Ok(context) = dictation::context::account(provider, &chosen.home, &st.accounts.env)
            else {
                return Some(Err(Error::Unavailable));
            };
            let choice = HarnessChoice::dream(provider, dream, settings.summary_model.as_deref());
            let Ok(model) = choose_harness_model(st, &config, &context, choice.model).await else {
                return Some(Err(Error::Unavailable));
            };
            return Some(
                dictation::harness::run_prompt(st, &context, &model, choice.effort, system_prompt, input, choice.timeout)
                    .await
                    .map_err(provider_error),
            );
        }
    };
    if primary.is_ok() {
        return Some(primary);
    }
    if let Some(fb) = settings.summary_fallback.as_ref() {
        return Some(
            run_best_harness_prompt(
                st,
                &config,
                &fb.provider,
                HarnessChoice::dream(&fb.provider, dream, fb.model.as_deref()),
                system_prompt,
                input,
            )
            .await,
        );
    }
    Some(primary)
}

async fn run_best_harness_prompt(
    st: &Arc<AppState>,
    config: &dictation::model::OrganizationConfig,
    provider: &str,
    choice: HarnessChoice<'_>,
    system_prompt: &str,
    input: &str,
) -> Result<String, Error> {
    if !matches!(provider, "claude" | "codex") {
        return Err(Error::Invalid);
    }
    let homes = ordered_harness_homes(st, provider).await;
    if homes.is_empty() {
        return Err(Error::Unavailable);
    }
    let mut last_err = Error::Unavailable;
    for home in homes.into_iter().take(3) {
        let Ok(context) = dictation::context::account(provider, &home, &st.accounts.env) else {
            continue;
        };
        let Ok(model) = choose_harness_model(st, config, &context, choice.model).await else {
            continue;
        };
        match dictation::harness::run_prompt(st, &context, &model, choice.effort, system_prompt, input, choice.timeout)
            .await
        {
            Ok(text) => return Ok(text),
            Err(code) => {
                last_err = provider_error(code);
                if matches!(
                    code,
                    "dictation_catalog_rate_limited"
                        | "dictation_account_busy"
                        | "dictation_organization_failed"
                        | "dictation_context_unavailable"
                ) {
                    continue;
                }
                return Err(last_err);
            }
        }
    }
    Err(last_err)
}

async fn choose_harness_model(
    st: &AppState,
    config: &dictation::model::OrganizationConfig,
    context: &dictation::context::Context,
    preferred: Option<&str>,
) -> Result<String, &'static str> {
    let preferred = preferred.map(str::trim).filter(|m| !m.is_empty());
    if let Ok((models, _)) = st
        .dictation_models
        .get_context(&st.accounts, &st.dictation_slots, context, false)
        .await
    {
        if let Some(pref) = preferred {
            if let Some(exact) = models
                .iter()
                .find_map(|m| m["id"].as_str().filter(|id| *id == pref))
            {
                return Ok(exact.to_owned());
            }
            let lower = pref.to_ascii_lowercase();
            // Versão fixa só ganha o prefixo do catálogo (`conta/`): por trecho, `claude-sonnet-5` viraria
            // `claude-sonnet-5-5`.
            let pinned = context.provider == "claude" && lower.starts_with("claude-");
            let matches = |id: &str| {
                if pinned {
                    id.rsplit_once('/').is_some_and(|(_, name)| name == lower)
                } else {
                    id.contains(&lower)
                }
            };
            if let Some(matched) = models.iter().find_map(|m| {
                m["id"]
                    .as_str()
                    .filter(|id| matches(&id.to_ascii_lowercase()))
            }) {
                return Ok(matched.to_owned());
            }
            // O CLI do Claude aceita aliases curtos (`haiku`, `sonnet`, `opus`) e versões diretamente.
            if context.provider == "claude" {
                return Ok(pref.to_owned());
            }
            // Modelo escolhido fora do catálogo desta conta: outra conta tenta, sem trocar o modelo.
            return Err("dictation_model_unavailable");
        } else {
            // Sem modelo escolhido, prioriza variante leve para não consumir cota de Opus à toa.
            let needle = if context.provider == "claude" {
                "haiku"
            } else {
                "mini"
            };
            if let Some(light) = models.iter().find_map(|m| {
                m["id"]
                    .as_str()
                    .filter(|id| id.to_ascii_lowercase().contains(needle))
            }) {
                return Ok(light.to_owned());
            }
        }
    } else if let Some(pref) = preferred {
        return Ok(pref.to_owned());
    }
    rename_suggestion::harness_model(st, config, context).await
}

/// Espera após recusa de saldo ou autenticação na API externa de resumo, evitando bater a cada
/// nova conversa numa conta sem crédito e saturar o log enquanto o plano B local assume.
const API_REFUSAL_COOLDOWN: Duration = Duration::from_secs(6 * 60 * 60);
/// Teto do corpo de erro lido só para classificar saldo/autenticação sem guardar texto livre.
const ERROR_BODY_LIMIT: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApiRefusal {
    Billing,
    Auth,
}

impl ApiRefusal {
    fn as_str(self) -> &'static str {
        match self {
            Self::Billing => "billing",
            Self::Auth => "auth",
        }
    }
}

fn classify_api_refusal(provider: &str, status: u16, body: &[u8]) -> Option<ApiRefusal> {
    let text = || String::from_utf8_lossy(body).to_ascii_lowercase();
    match status {
        401 => Some(ApiRefusal::Auth),
        // No OpenRouter, o 403 também bloqueia só a entrada (moderação, guardrail): com `error.message` legível,
        // pausa apenas se ela fala da chave; o texto da entrada ecoado em outros campos não conta.
        403 if provider == "openrouter" => {
            let message = serde_json::from_slice::<Value>(body).ok().and_then(|v| {
                v.pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase)
            });
            match message {
                Some(message)
                    if !message
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|word| word == "key") =>
                {
                    None
                }
                _ => Some(ApiRefusal::Auth),
            }
        }
        403 => Some(ApiRefusal::Auth),
        402 => Some(ApiRefusal::Billing),
        400 => {
            let body_text = text();
            (body_text.contains("credit balance")
                || body_text.contains("insufficient credits")
                || body_text.contains("purchase credits"))
            .then_some(ApiRefusal::Billing)
        }
        _ => None,
    }
}

#[derive(Default)]
struct ApiCooldown {
    until: HashMap<(&'static str, String), Duration>,
}

impl ApiCooldown {
    fn is_paused(&self, provider: &'static str, key_hash: &str, now: Duration) -> bool {
        self.until
            .get(&(provider, key_hash.to_owned()))
            .is_some_and(|until| now < *until)
    }

    fn pause(&mut self, provider: &'static str, key_hash: String, now: Duration) {
        self.until.retain(|_, until| now < *until);
        self.until.insert((provider, key_hash), now + API_REFUSAL_COOLDOWN);
    }
}

fn api_cooldown_state() -> (&'static Instant, &'static Mutex<ApiCooldown>) {
    static BORN: OnceLock<Instant> = OnceLock::new();
    static COOLDOWN: OnceLock<Mutex<ApiCooldown>> = OnceLock::new();
    (
        BORN.get_or_init(Instant::now),
        COOLDOWN.get_or_init(Default::default),
    )
}

fn api_key_hash(api_key: &str) -> String {
    hangar_core::ids::sha256_hex(api_key.as_bytes())
}

fn api_is_paused(provider: &'static str, key_hash: &str) -> bool {
    let (born, lock) = api_cooldown_state();
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    guard.is_paused(provider, key_hash, born.elapsed())
}

fn api_pause(provider: &'static str, key_hash: String) {
    let (born, lock) = api_cooldown_state();
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    guard.pause(provider, key_hash, born.elapsed());
}

async fn read_error_prefix(mut response: reqwest::Response) -> Vec<u8> {
    let mut out = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let take = ERROR_BODY_LIMIT.saturating_sub(out.len()).min(chunk.len());
        out.extend_from_slice(&chunk[..take]);
        if out.len() >= ERROR_BODY_LIMIT {
            break;
        }
    }
    out
}

async fn record_api_error(
    provider: &'static str,
    label: &'static str,
    key_hash: String,
    model: &str,
    response: reqwest::Response,
) -> Error {
    let status = response.status().as_u16();
    let err_body = read_error_prefix(response).await;
    if let Some(refusal) = classify_api_refusal(provider, status, &err_body) {
        api_pause(provider, key_hash);
        tracing::warn!(
            status,
            model,
            reason = refusal.as_str(),
            "API {label} de resumo respondeu com erro"
        );
    } else {
        tracing::warn!(status, model, "API {label} de resumo respondeu com erro");
    }
    Error::Unavailable
}

pub(super) async fn run_anthropic_messages(
    api_key: &str,
    model: &str,
    system_prompt: &str,
    input: &str,
    timeout: Duration,
) -> Result<String, Error> {
    let key_hash = api_key_hash(api_key);
    if api_is_paused("anthropic", &key_hash) {
        return Err(Error::Unavailable);
    }
    let client = crate::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| Error::Unavailable)?;
    let body = json!({
        "model": model,
        "max_tokens": 4096,
        "temperature": 0,
        "system": system_prompt,
        "messages": [{"role": "user", "content": input}],
    });
    let response = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .header("user-agent", "hangar/1.0")
        .body(body.to_string())
        .send()
        .await
        .map_err(|_| Error::Unavailable)?;
    if !response.status().is_success() {
        return Err(record_api_error("anthropic", "Anthropic", key_hash, model, response).await);
    }
    let bytes = response.bytes().await.map_err(|_| Error::Unavailable)?;
    let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
    let text = parsed["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    if text.trim().is_empty() {
        return Err(Error::Invalid);
    }
    Ok(text)
}

pub(super) async fn run_openrouter_chat(
    api_key: &str,
    model: &str,
    system_prompt: &str,
    input: &str,
    timeout: Duration,
) -> Result<String, Error> {
    let key_hash = api_key_hash(api_key);
    if api_is_paused("openrouter", &key_hash) {
        return Err(Error::Unavailable);
    }
    let client = crate::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| Error::Unavailable)?;
    let mut body = json!({
        "model": model,
        "max_tokens": 4096,
        "temperature": 0,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": input}
        ],
    });
    if !model.contains(':') {
        body["provider"] = json!({"sort": "throughput"});
    }
    let response = client
        .post("https://openrouter.ai/api/v1/chat/completions")
        .bearer_auth(api_key)
        .header("content-type", "application/json")
        .header("user-agent", "hangar/1.0")
        .body(body.to_string())
        .send()
        .await
        .map_err(|_| Error::Unavailable)?;
    if !response.status().is_success() {
        return Err(record_api_error("openrouter", "OpenRouter", key_hash, model, response).await);
    }
    let bytes = response.bytes().await.map_err(|_| Error::Unavailable)?;
    let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
    let text = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if text.trim().is_empty() {
        return Err(Error::Invalid);
    }
    Ok(text)
}

fn provider_error(code: &str) -> Error {
    match code {
        "dictation_api_invalid_response" | "dictation_organization_failed" => Error::Invalid,
        _ => Error::Unavailable,
    }
}

/// Onde a posição já resumida apareceu na última leitura de cada transcript: a volta seguinte começa
/// ali em vez de analisar o arquivo inteiro de novo.
static RESUME_AT: std::sync::LazyLock<Mutex<HashMap<std::path::PathBuf, u64>>> =
    std::sync::LazyLock::new(Mutex::default);
const RESUME_LIMIT: usize = 4096;

struct Reading {
    prefixes: Vec<String>,
    since: f64,
    resumed: u64,
    boundary: bool,
    internal: bool,
    found_at: Option<u64>,
    /// Linhas lidas na última janela do filtro do `--resume` e a última que ficou antes dela.
    recent: std::collections::VecDeque<(f64, u64)>,
    anchor: Option<u64>,
}

impl Reading {
    fn new(since: f64, resumed: u64) -> Self {
        let prefixes = crate::search::internal_prefixes();
        Self {
            prefixes,
            since,
            resumed,
            boundary: false,
            internal: false,
            found_at: None,
            recent: Default::default(),
            anchor: None,
        }
    }

    fn observe(&mut self, batch: &mut Capture, ts: f64, event: hangar_api::chat::ChatEvent) {
        if !ts.is_finite() || event.queued_ts.is_some() {
            return;
        }
        let waiting = batch.waiting();
        if waiting && let Some(at) = event.offset {
            self.recent.push_back((ts, at));
            while self.recent.front().is_some_and(|(old, _)| *old < ts - history::REWRITE_WINDOW_S) {
                self.anchor = self.recent.pop_front().map(|(_, at)| at);
            }
        }
        self.see(batch, ts, &event);
        // A releitura começa uma janela antes da posição: o filtro do `--resume` precisa das linhas dela.
        if waiting && !batch.waiting() && event.offset.is_some() {
            self.found_at = Some(self.anchor.unwrap_or(0));
        }
    }

    fn see(&mut self, batch: &mut Capture, ts: f64, event: &hangar_api::chat::ChatEvent) {
        // Antes do início da captura ou durante a pausa, o evento só serve para achar a posição
        // já resumida; o texto dele não vai ao resumidor.
        if ts < self.since || (self.resumed > 0 && ts.floor() <= self.resumed as f64) {
            batch.skip_paused(&event.id);
            return;
        }
        let Some(text) = event.text.as_deref() else {
            return;
        };
        let role = match event.kind {
            ChatKind::Notice if text == "compacted" => {
                self.boundary = batch.has_events();
                return;
            }
            ChatKind::UserMsg => Role::User,
            ChatKind::AssistantMsg => Role::Assistant,
            _ => return,
        };
        if role == Role::User
            && self
                .prefixes
                .iter()
                .any(|prefix| text.trim_start().starts_with(prefix))
        {
            self.internal = true;
            return;
        }
        batch.observe_at(&event.id, role, text, ts);
    }
}

fn scan(
    batch: &mut Capture,
    request: &history::HistoryRequest,
    from: u64,
    since: f64,
    resumed: u64,
) -> Result<Reading, Error> {
    let mut reading = Reading::new(since, resumed);
    history::each_dated_event(request, from, |ts, event| reading.observe(batch, ts, event))?;
    Ok(reading)
}

// O horário de certas mensagens do Codex está na linha do rollout e não no ChatEvent.
fn read_events(
    batch: &mut Capture,
    row: &SessionRow,
    home: &Path,
    claude: &Path,
    since: f64,
    resumed: u64,
) -> Result<bool, Error> {
    let mut info = crate::locate::info_of(row, claude);
    info.provider = row.provider.clone();
    info.history = serde_json::Value::Null;
    let reading = if row.transfer_id.is_some() {
        let events = crate::speech::history::transfer_history::published_history(
            home,
            &row.name,
            &info,
            usize::MAX,
        )?
        .ok_or(Error::UnknownProject)?;
        let mut reading = Reading::new(since, resumed);
        for event in events {
            reading.observe(batch, event.ts.unwrap_or(since), event);
        }
        reading
    } else {
        let request = info.history_request(None).ok_or(Error::UnknownProject)?;
        let resume = || RESUME_AT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let from = if batch.waiting() { resume().get(&request.jsonl).copied().unwrap_or(0) } else { 0 };
        let mut reading = scan(batch, &request, from, since, resumed)?;
        // Transcript regravado: a posição já não está depois do ponto lembrado.
        if from > 0 && batch.waiting() {
            reading = scan(batch, &request, 0, since, resumed)?;
        }
        let mut resume = resume();
        if resume.len() >= RESUME_LIMIT {
            resume.retain(|path, _| path.exists());
        }
        match reading.found_at {
            Some(at) if resume.len() < RESUME_LIMIT || resume.contains_key(&request.jsonl) => {
                resume.insert(request.jsonl.clone(), at);
            }
            Some(_) => {}
            None => {
                resume.remove(&request.jsonl);
            }
        }
        reading
    };
    if reading.internal {
        return Err(Error::UnknownProject);
    }
    Ok(reading.boundary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dream_choice_only_replaces_the_claude_model() {
        let dream = hangar_dream::config::Config {
            model: "claude-opus-5-6".into(),
            effort: Some("high".into()),
            ..Default::default()
        };
        let claude = HarnessChoice::dream("claude", &dream, Some("haiku"));
        assert_eq!((claude.model, claude.effort), (Some("claude-opus-5-6"), Some("high")));
        let codex = HarnessChoice::dream("codex", &dream, Some("gpt-5.4"));
        assert_eq!((codex.model, codex.effort), (Some("gpt-5.4"), None));
    }
    use hangar_memory::store::Store;
    use serde_json::json;

    #[test]
    fn memory_summary_rejects_bad_responses_and_retries_transient_failures() {
        assert!(matches!(
            provider_error("dictation_api_invalid_response"),
            Error::Invalid
        ));
        assert!(matches!(
            provider_error("dictation_api_rate_limited"),
            Error::Unavailable
        ));
    }

    #[test]
    fn memory_summary_destination_hides_secrets_and_pins_the_endpoint_and_model() {
        let mut config = dictation::model::OrganizationConfig {
            llm_base_url: "https://api.example/v1/private-path".into(),
            llm_api_key: "secret".into(),
            llm_model: "modelo".into(),
            ..Default::default()
        };
        let (first, label) = destination(&config).unwrap();
        assert_eq!(label, "api.example · modelo");
        config.llm_api_key = "rotated".into();
        assert_eq!(destination(&config).unwrap().0, first);
        config.llm_model = "novo".into();
        assert_ne!(destination(&config).unwrap().0, first);
        config.llm_model = "modelo".into();
        config.llm_base_url = "https://api.example/v2".into();
        assert_ne!(destination(&config).unwrap().0, first);
    }

    #[test]
    fn memory_summary_reads_the_end_of_each_previous_file_before_following_the_switch() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let cwd = dir.join("src");
        std::fs::create_dir(&cwd).unwrap();
        settings::set(dir, true).unwrap();
        let current = settings::configure(dir, true, Some(SummaryMode::Session)).unwrap();
        remember_project(dir, "life", &cwd);
        let project = project::resolve(&dir.join("memory"), &cwd).unwrap();
        let line = |id: &str, minute: u32, text: &str| {
            let time = format!("2026-01-01T00:{minute:02}:00Z");
            json!({"type":"user","uuid":id,"timestamp":time,"message":{"role":"user","content":text}})
                .to_string()
        };
        let old = dir.join("antiga.jsonl");
        let middle = dir.join("meio.jsonl");
        let new = dir.join("nova.jsonl");
        let authorized = |sid: &str, path: &Path| Scope {
            provider: "claude".into(),
            name: "tema".into(),
            key: Some("life".into()),
            sid: Some(sid.into()),
            project: project.clone(),
            transcript: Some(path.to_string_lossy().into_owned()),
            transfer: None,
            claude_terminal: false,
            public_life: "k:life".into(),
            cwd: cwd.clone(),
            life: "k:life".into(),
            generation: current.generation,
        };
        let transcript = |path: &Path, sid: &str| summary::Transcript {
            path: path.to_string_lossy().into_owned(),
            sid: Some(sid.into()),
            attempts: 0,
        };
        let read = |sid: &str, path: &Path, reading: &Path, tail: Option<&summary::Transcript>| {
            let row: SessionRow =
                serde_json::from_value(json!({"name":"tema","provider":"claude","jsonl":reading}))
                    .unwrap();
            let (_, batch, _, switched) =
                gather(dir, &authorized(sid, path), "life", &row, dir, dir, 1.0, 0, tail).unwrap();
            (batch, switched)
        };
        let commit = |sid: &str, path: &Path, batch: &Capture| {
            in_scope(dir, &authorized(sid, path), None, |store| {
                batch.commit(store, "claude", sid, r#"{"summary":"Resumo","sources":[1]}"#)
            })
            .unwrap();
        };
        // A lista vem do disco a cada consulta, como depois de um reinício.
        let earlier = |current: &Path| {
            summary::earlier_transcript(dir, "life", &current.to_string_lossy()).unwrap()
        };
        std::fs::write(&old, format!("{}\n", line("a", 1, "pedido antigo"))).unwrap();
        let (first, _) = read("antiga", &old, &old, None);
        commit("antiga", &old, &first);
        // Uma fala a mais na conversa antiga e o /clear para a do meio.
        std::fs::write(
            &old,
            format!("{}\n{}\n", line("a", 1, "pedido antigo"), line("b", 2, "pedido depois")),
        )
        .unwrap();
        std::fs::write(&middle, format!("{}\n", line("c", 3, "pedido do meio"))).unwrap();
        assert_eq!(earlier(&middle), Some(transcript(&old, "antiga")));
        let (tail, switched) = read("meio", &middle, &old, Some(&transcript(&old, "antiga")));
        assert!(!switched);
        let input = tail.input();
        assert!(input.contains("pedido depois"));
        assert!(!input.contains("pedido antigo") && !input.contains("pedido do meio"));
        commit("antiga", &middle, &tail);
        summary::finish_transcript(dir, "life", &old.to_string_lossy()).unwrap();
        // O arquivo do meio entra na lista ao ser seguido, mas troca de novo antes de gravar lote.
        let (unsaved, switched) = read("meio", &middle, &middle, None);
        assert!(switched);
        assert!(unsaved.input().contains("pedido do meio"));
        std::fs::write(&new, format!("{}\n", line("d", 4, "pedido novo"))).unwrap();
        assert_eq!(earlier(&new), Some(transcript(&middle, "meio")));
        // A posição guardada é da conversa antiga: o arquivo do meio é lido desde o começo.
        let (tail, switched) = read("nova", &new, &middle, Some(&transcript(&middle, "meio")));
        assert!(switched);
        assert!(tail.input().contains("pedido do meio"));
        summary::finish_transcript(dir, "life", &middle.to_string_lossy()).unwrap();
        assert_eq!(earlier(&new), None);
        let (next, _) = read("nova", &new, &new, None);
        assert!(next.input().contains("pedido novo"));
    }

    #[test]
    fn memory_summary_rejects_rebinding_the_same_life() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let cwd = dir.join("src");
        let other = dir.join("other");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir(&other).unwrap();
        settings::set(dir, true).unwrap();
        settings::configure(dir, true, Some(SummaryMode::Session)).unwrap();
        let root = dir.join("memory");
        remember_project(dir, "life", &cwd);
        require_origin(&root, "life", &project::resolve(&root, &cwd).unwrap()).unwrap();
        project::bind(&root, &cwd, &other).unwrap();
        remember_project(dir, "life", &cwd);
        assert!(require_origin(&root, "life", &project::resolve(&root, &cwd).unwrap()).is_err());
    }

    #[test]
    fn memory_summary_flushes_short_conversations_after_ten_minutes() {
        let written = SystemTime::UNIX_EPOCH;
        assert!(!idle(written, written + Duration::from_secs(599)));
        assert!(idle(written, written + Duration::from_secs(600)));
    }

    #[test]
    fn memory_summary_incremental_reads_the_six_native_transcripts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("store"));
        let time = "2026-01-01T00:00:00Z";
        let pi = json!({"type":"message","id":"a","timestamp":time,"message":{"role":"user","content":[{"type":"text","text":"pedido"}]}});
        for (provider, line) in [
            (
                "claude",
                json!({"type":"user","uuid":"a","timestamp":time,"message":{"role":"user","content":"pedido"}}),
            ),
            (
                "codex",
                json!({"type":"response_item","timestamp":time,"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"pedido"}]}}),
            ),
            ("pi", pi.clone()),
            ("omp", pi),
            (
                "kimi",
                json!({"type":"context.append_message","time":1767225600000_u64,"message":{"id":"a","role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"pedido"}]}}),
            ),
            (
                "antigravity",
                json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","created_at":time,"content":"<USER_REQUEST>\npedido\n</USER_REQUEST>"}),
            ),
        ] {
            let path = dir.path().join(format!("{provider}.jsonl"));
            std::fs::write(&path, format!("{line}\n")).unwrap();
            let row: SessionRow =
                serde_json::from_value(json!({"name":"tema","provider":provider,"jsonl":path}))
                    .unwrap();
            let mut batch = Capture::begin(&store, "key", "tema").unwrap();
            read_events(&mut batch, &row, dir.path(), dir.path(), 1.0, 0).unwrap();
            assert!(batch.input().contains("pedido"), "{provider}");
        }
    }

    #[test]
    fn memory_summary_finds_the_saved_position_before_the_capture_start() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("store"));
        let path = dir.path().join("claude.jsonl");
        let line = |id: &str, time: &str, text: &str| {
            json!({"type":"user","uuid":id,"timestamp":time,"message":{"role":"user","content":text}})
                .to_string()
        };
        let old = line("a", "2026-01-01T00:00:00Z", "pedido antigo");
        std::fs::write(&path, format!("{old}\n")).unwrap();
        let row: SessionRow =
            serde_json::from_value(json!({"name":"tema","provider":"claude","jsonl":path}))
                .unwrap();
        let mut first = Capture::begin(&store, "key", "tema").unwrap();
        read_events(&mut first, &row, dir.path(), dir.path(), 1.0, 0).unwrap();
        first.skip(dir.path(), 7, "claude", "conversa").unwrap();
        let new = line("b", "2026-01-01T00:01:00Z", "pedido novo");
        std::fs::write(&path, format!("{old}\n{new}\n")).unwrap();
        let mut batch = Capture::begin(&store, "key", "tema").unwrap();
        batch.resume_skipped(dir.path(), 7).unwrap();
        // A troca de modelo levou o início da captura para depois da posição salva.
        read_events(&mut batch, &row, dir.path(), dir.path(), 1_767_225_601.0, 0).unwrap();
        assert!(batch.ready(true).unwrap());
        assert!(batch.input().contains("pedido novo"));
        assert!(!batch.input().contains("pedido antigo"));
    }

    #[test]
    fn memory_summary_rereads_only_from_the_saved_position() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("store"));
        let path = dir.path().join("claude.jsonl");
        let line = |id: &str, minute: u32, text: &str| {
            let time = format!("2026-01-01T00:{minute:02}:00Z");
            json!({"type":"user","uuid":id,"timestamp":time,"message":{"role":"user","content":text}})
                .to_string()
        };
        let internal = line("z", 0, &crate::search::internal_prefixes()[0]);
        let padding = "#".repeat(internal.len());
        let old = line("o", 0, "pedido velho");
        let (a, b, c) = (line("a", 5, "pedido a"), line("b", 6, "pedido b"), line("c", 7, "pedido c"));
        let row: SessionRow =
            serde_json::from_value(json!({"name":"tema","provider":"claude","jsonl":path}))
                .unwrap();
        std::fs::write(&path, format!("{padding}\n{old}\n{a}\n")).unwrap();
        let mut first = Capture::begin(&store, "key", "tema").unwrap();
        read_events(&mut first, &row, dir.path(), dir.path(), 1.0, 0).unwrap();
        first.skip(dir.path(), 7, "claude", "conversa").unwrap();
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let mut batch = Capture::begin(&store, "key", "tema").unwrap();
            batch.resume_skipped(dir.path(), 7).unwrap();
            read_events(&mut batch, &row, dir.path(), dir.path(), 1.0, 0).map(|_| batch.input())
        };
        let input = read(&format!("{padding}\n{old}\n{a}\n{b}\n")).unwrap();
        assert!(input.contains("pedido b") && !input.contains("pedido a"));
        // A próxima leitura começa na linha mais nova fora da janela do `--resume` antes da posição.
        let at = RESUME_AT.lock().unwrap().get(&path).copied();
        assert_eq!(at, Some(padding.len() as u64 + 1));
        // O que veio antes dela não é lido de novo, e a cópia de `--resume` da posição continua descartada.
        let input = read(&format!("{internal}\n{old}\n{a}\n{b}\n{c}\n{a}\n")).unwrap();
        assert!(input.contains("pedido b") && input.contains("pedido c") && !input.contains("pedido a"));
        // Ponto lembrado depois da posição salva: a leitura recomeça do início do arquivo.
        let after_c = (padding.len() + old.len() + a.len() + b.len() + c.len() + 5) as u64;
        RESUME_AT.lock().unwrap().insert(path.clone(), after_c);
        let input = read(&format!("{padding}\n{old}\n{a}\n{b}\n{c}\n")).unwrap();
        assert!(input.contains("pedido b") && input.contains("pedido c"));
    }

    #[test]
    fn memory_summary_keeps_an_account_whose_spent_window_already_reset() {
        let row = |reset: f64| {
            json!({"janelas":[{"rotulo":"5h","pct":100.0,"reset_ts":reset,"por_modelo":false}]})
        };
        assert!(spent(&row(2_000.0), 1_000.0));
        assert!(!spent(&row(500.0), 1_000.0));
        assert!(spent(
            &json!({"janelas":[{"rotulo":"7d","pct":100.0,"reset_ts":null}]}),
            1_000.0
        ));
        assert!(!spent(
            &json!({"janelas":[{"rotulo":"5h","pct":100.0,"por_modelo":true}]}),
            1_000.0
        ));
    }

    #[test]
    fn api_refusal_classifies_billing_and_auth_without_caching_transient_errors() {
        let low_credit = br#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API."}}"#;
        assert_eq!(classify_api_refusal("anthropic", 400, low_credit), Some(ApiRefusal::Billing));
        // Corte no meio de UTF-8 multibyte continua classificando pelo texto válido.
        let mut truncated = low_credit.to_vec();
        truncated.extend_from_slice(&[0xC3]);
        assert_eq!(classify_api_refusal("anthropic", 400, &truncated), Some(ApiRefusal::Billing));
        assert_eq!(classify_api_refusal("openrouter", 402, b"{}"), Some(ApiRefusal::Billing));
        assert_eq!(classify_api_refusal("anthropic", 401, b"{}"), Some(ApiRefusal::Auth));
        assert_eq!(classify_api_refusal("anthropic", 403, b"{}"), Some(ApiRefusal::Auth));
        assert_eq!(classify_api_refusal("openrouter", 403, br#"{"error":{"message":"Key disabled"}}"#), Some(ApiRefusal::Auth));
        // Bloqueio só da entrada no OpenRouter (403) não pausa a chave inteira.
        assert_eq!(
            classify_api_refusal("openrouter", 403, br#"{"error":{"message":"Your chosen model requires moderation and your input was flagged"}}"#),
            None
        );
        assert_eq!(
            classify_api_refusal("openrouter", 403, br#"{"error":{"message":"Request blocked: prompt injection patterns detected","metadata":{"patterns":["ignore_previous"]}}}"#),
            None
        );
        assert_eq!(
            classify_api_refusal("openrouter", 403, br#"{"error":{"message":"Your input was flagged","metadata":{"flagged_input":"my api key"}}}"#),
            None
        );
        assert_eq!(
            classify_api_refusal("openrouter", 403, br#"{"error":{"message":"Blocked keyword in prompt"}}"#),
            None
        );
        assert_eq!(classify_api_refusal("openrouter", 403, b"<html>Forbidden</html>"), Some(ApiRefusal::Auth));
        assert_eq!(classify_api_refusal("anthropic", 400, br#"{"error":{"message":"invalid prompt"}}"#), None);
        assert_eq!(classify_api_refusal("anthropic", 429, b"{}"), None);
        assert_eq!(classify_api_refusal("anthropic", 500, b"{}"), None);
    }

    #[test]
    fn api_cooldown_pauses_only_the_failing_key_until_window_expires() {
        let mut cooldown = ApiCooldown::default();
        let t = Duration::ZERO;
        assert!(!cooldown.is_paused("anthropic", "k1", t));
        cooldown.pause("anthropic", "k1".into(), t);
        assert!(cooldown.is_paused("anthropic", "k1", t + Duration::from_secs(60)));
        assert!(cooldown.is_paused("anthropic", "k1", t + API_REFUSAL_COOLDOWN - Duration::from_secs(1)));
        // Trocar a chave ou usar outro provedor tenta imediatamente.
        assert!(!cooldown.is_paused("anthropic", "k2", t + Duration::from_secs(60)));
        assert!(!cooldown.is_paused("openrouter", "k1", t + Duration::from_secs(60)));
        // Ao expirar a janela, libera para nova tentativa.
        assert!(!cooldown.is_paused("anthropic", "k1", t + API_REFUSAL_COOLDOWN));
    }
}
