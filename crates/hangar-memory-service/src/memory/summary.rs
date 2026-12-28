//! Captura agendada fora do envio e somente para a vida autorizada.
mod pending;
mod progress;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use hangar_account_catalog::AccountCatalog;
use hangar_api::chat::ChatKind;
use hangar_api::session::{SessionRow, same_life};
use hangar_core::llm_request;
use hangar_memory::{
    Error,
    layer::{self, Layer},
    origins::{active, origin_path, remember_project},
    project,
    settings::{self, Settings, SummaryMode},
    store::Store,
    summary::{self, Capture, CommitOutcome, Rejection, Role},
};
use serde_json::{Value, json};

use self::progress::{Position, Progress};
use super::{Scope, scope, transcript_info};
use crate::host::{Host, MemoryState, Writer, WriterCall, WriterConfig};
use crate::host::uptime;
use hangar_transcript::history;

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

fn destination(config: &WriterConfig) -> Option<(String, String)> {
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

pub(super) async fn available_apis(st: &Arc<MemoryState>) -> AvailableApis {
    let dictation_cfg = st.host.writer_config().await.ok();
    let dictation = dictation_cfg.as_ref().and_then(destination);
    let dictation_model = dictation_cfg
        .as_ref()
        .map(|cfg| cfg.llm_model.trim().to_owned())
        .filter(|m| !m.is_empty());
    let state = st.clone();
    let (dream_api, openrouter, claude_harness, codex_harness) = tokio::task::spawn_blocking(move || {
        let ready = |provider| state.host.has_cli(provider) && !state.host.account_homes(provider).is_empty();
        let (claude_ok, codex_ok) = (ready("claude"), ready("codex"));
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
/// Espera depois de cada falha seguida da mesma conversa; a última vale para as demais.
const BACKOFF: [Duration; 4] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
    Duration::from_secs(60 * 60),
];
const TIMEOUT: Duration = Duration::from_secs(60);
/// Com esforço escolhido o modelo pensa antes de responder.
const EFFORT_TIMEOUT: Duration = Duration::from_secs(180);
/// A revisão do Sonho lê e responde muito mais que um resumo.
const DREAM_TIMEOUT: Duration = Duration::from_secs(600);

/// Prazo e tamanho da resposta de uma chamada direta à API.
#[derive(Clone, Copy)]
struct ApiLimits {
    timeout: Duration,
    max_tokens: u32,
}

// O Claude novo pensa sem que se peça, e o raciocínio gasta o mesmo teto da resposta.
const SUMMARY_LIMITS: ApiLimits = ApiLimits { timeout: EFFORT_TIMEOUT, max_tokens: 8_000 };
const HABITS_LIMITS: ApiLimits = SUMMARY_LIMITS;
const DREAM_LIMITS: ApiLimits = ApiLimits { timeout: DREAM_TIMEOUT, max_tokens: 16_000 };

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

    fn call(self, model: &'a str, system_prompt: &'a str, input: &'a str) -> WriterCall<'a> {
        WriterCall { model, effort: self.effort, system_prompt, input, timeout: self.timeout }
    }
}

struct Wait {
    until: Duration,
    failures: usize,
}

/// Conversas que falharam: cada uma espera por si, sem segurar as outras.
#[derive(Default)]
struct Retries(HashMap<String, Wait>);

impl Retries {
    fn waiting(&self, key: &str, now: Duration) -> bool {
        self.0.get(key).is_some_and(|wait| now < wait.until)
    }

    fn postpone(&mut self, key: &str, now: Duration) -> Duration {
        let wait = self.0.entry(key.to_owned()).or_insert(Wait { until: now, failures: 0 });
        let delay = BACKOFF[wait.failures.min(BACKOFF.len() - 1)];
        wait.failures += 1;
        wait.until = now + delay;
        delay
    }

    /// Volta logo, sem contar falha: a espera da próxima falha de verdade continua a mesma.
    fn hold(&mut self, key: &str, now: Duration) -> Duration {
        let wait = self.0.entry(key.to_owned()).or_insert(Wait { until: now, failures: 0 });
        wait.until = now + TICK;
        TICK
    }

    fn done(&mut self, key: &str) {
        self.0.remove(key);
    }

    /// Sai quem deixou de ser tentado; quem ainda falha volta antes disso com a contagem.
    fn prune(&mut self, now: Duration) {
        let kept = BACKOFF[BACKOFF.len() - 1] * 2;
        self.0.retain(|_, wait| now.saturating_sub(wait.until) < kept);
    }
}

/// Deixa a conversa para a próxima tentativa e registra qual e por quê.
fn postpone(retry: &mut Retries, key: &str, session: &str, error: &Error) {
    let wait = retry.postpone(key, uptime());
    tracing::info!(
        code = "memory_summary_postponed",
        session,
        reason = %error,
        wait_s = wait.as_secs(),
        "resumo da conversa adiado; as outras seguem"
    );
}

/// Adia a conversa por falta de vaga local.
fn hold(retry: &mut Retries, key: &str, session: &str) {
    let wait = retry.hold(key, uptime());
    tracing::info!(
        code = "memory_summary_postponed",
        session,
        reason = "local_busy",
        wait_s = wait.as_secs(),
        "sem vaga local para o resumo; a conversa volta logo"
    );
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

/// Por que a memória não aceita a conversa neste projeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    /// A conversa não tem projeto de origem registrado.
    OriginMissing,
    OriginUnreadable,
    /// A origem registrada é outro projeto.
    OriginChanged,
    /// A pasta da conversa hoje é de outro projeto.
    Moved,
    StorageLinked,
    Paused,
    /// O projeto foi pausado e retomado desde `expected`.
    Resumed,
    Shared,
}

fn refusal(
    dir: &Path,
    root: &Path,
    scope: &Scope,
    project: &Project,
    expected: Option<&Project>,
) -> Result<Option<Refusal>, Error> {
    let Some(key) = scope.key.as_deref() else {
        return Ok(Some(Refusal::OriginMissing));
    };
    match std::fs::read(origin_path(root, key)?) {
        Ok(origin) if origin == scope.project.as_bytes() => {}
        Ok(_) => return Ok(Some(Refusal::OriginChanged)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Some(Refusal::OriginMissing));
        }
        Err(_) => return Ok(Some(Refusal::OriginUnreadable)),
    }
    Ok(if project.id != scope.project {
        Some(Refusal::Moved)
    } else if settings::private_root(root)?.is_symlink() {
        Some(Refusal::StorageLinked)
    } else if project.resumed == u64::MAX {
        Some(Refusal::Paused)
    } else if expected.is_some_and(|previous| previous != project) {
        Some(Refusal::Resumed)
    } else if hangar_memory::privacy::excluded(dir, scope.identity()) {
        Some(Refusal::Shared)
    } else {
        None
    })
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
pub async fn before_close(st: &Arc<MemoryState>, name: &str) {
    let Ok(current) = settings::read(&st.hangar_dir) else {
        return;
    };
    if !active(&current) {
        return;
    }
    let attempt = async {
        let Ok(Some(row)) = st.host.fresh_session(name).await else {
            return;
        };
        let host = st.host.clone();
        let Ok(internal) = tokio::task::spawn_blocking(move || host.internal_paths()).await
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

pub fn spawn(st: Arc<MemoryState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut seen: HashMap<String, Stamp> = HashMap::new();
        let mut retry = Retries::default();
        loop {
            tokio::time::sleep(TICK).await;
            let Ok(settings) = settings::read(&st.hangar_dir) else {
                continue;
            };
            if !active(&settings) {
                seen.clear();
                progress::clear();
                retry = Retries::default();
                continue;
            }
            let Some(rows) = st.host.sessions().await else {
                continue;
            };
            let host = st.host.clone();
            let Ok(internal) = tokio::task::spawn_blocking(move || host.internal_paths()).await
            else {
                continue;
            };
            pending::drain(&st, &settings, &mut retry).await;
            let now = SystemTime::now();
            seen.retain(|life, _| rows.iter().any(|r| r.lifecycle_id.as_ref() == Some(life)));
            retry.prune(uptime());
            for row in rows.iter() {
                let (Some(life), Some(path)) = (&row.lifecycle_id, &row.jsonl) else {
                    continue;
                };
                if internal.contains(path) || retry.waiting(life, uptime()) {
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
                    Ok(End::Done | End::Refused) => {
                        retry.done(life);
                        seen.insert(life.clone(), stamp);
                    }
                    Ok(End::More) => {
                        retry.done(life);
                        seen.remove(life);
                    }
                    Ok(End::Busy) => hold(&mut retry, life, &row.name),
                    Err(Error::UnknownProject | Error::Disabled | Error::NotFound) => {}
                    Err(error) => postpone(&mut retry, life, &row.name, &error),
                }
            }
        }
    })
}

/// Em que pé a leitura parou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Ainda há lote para a próxima volta.
    More,
    Done,
    /// Nada mais a ler, mas o último lote ficou sem resumo: o modelo o errou nas duas tentativas.
    Refused,
    /// Sem vaga local para chamar o modelo; nada foi enviado.
    Busy,
}

/// Resultado de uma leitura: parou ou achou antes um arquivo anterior da vida com o fim por ler.
enum Step {
    Read(End),
    Earlier(summary::Transcript),
}

/// Lê a vida; o fim de cada arquivo que ela seguiu antes (depois de um /clear ou troca de arquivo)
/// é resumido e revisto antes do atual, também depois de um reinício, porque a lista fica no disco.
async fn process(
    st: &Arc<MemoryState>,
    row: &SessionRow,
    settings: &Settings,
    flush: bool,
    pending: Option<&pending::Job>,
) -> Result<End, Error> {
    // A lista anda a cada arquivo terminado; o teto só evita laço se ela parar de andar.
    for _ in 0..=summary::TRANSCRIPTS {
        match read(st, row, settings, flush, pending, None).await? {
            Step::Read(end) => return Ok(end),
            // Erro passageiro mantém o arquivo na lista para a próxima volta.
            Step::Earlier(old) => match read(st, row, settings, true, pending, Some(&old)).await? {
                Step::Read(End::Done | End::Refused) => {}
                Step::Read(End::Busy) => return Ok(End::Busy),
                Step::Read(End::More) | Step::Earlier(_) => return Ok(End::More),
            },
        }
    }
    Ok(End::More)
}

/// Tira da lista o arquivo anterior cujo fim já foi lido.
async fn finish(st: &MemoryState, key: &str, path: &str) -> Result<(), Error> {
    let (directory, key, path) = (st.hangar_dir.clone(), key.to_owned(), path.to_owned());
    tokio::task::spawn_blocking(move || summary::finish_transcript(&directory, &key, &path))
        .await
        .map_err(|_| Error::Unavailable)?
}

/// Mais uma falha ao ler o fim do arquivo anterior; a última o tira da lista.
async fn give_up(st: &MemoryState, key: &str, path: &str) -> Result<(), Error> {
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
    st: &Arc<MemoryState>,
    row: &SessionRow,
    settings: &Settings,
    flush: bool,
    pending: Option<&pending::Job>,
    tail: Option<&summary::Transcript>,
) -> Result<Step, Error> {
    if super::unread(row) {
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
        return Ok(Step::Read(End::Done));
    }
    let key = authorized.key.clone().ok_or(Error::UnknownProject)?;
    if let Some(job) = pending {
        job.check(st).await?;
    }
    let _in_flight = Running::acquire(&key)?;
    let home = st.list_home.clone().ok_or(Error::UnknownProject)?;
    let host = st.host.clone();
    let directory = st.hangar_dir.clone();
    let since = settings.capture_since;
    let closed_start = pending.map(|job| job.created);
    // O que entrou depois do fechamento pode ser de outra vida que retomou o mesmo arquivo.
    let closed_size = pending.filter(|_| tail.is_none()).map(|job| job.size);
    let mut initial = row.clone();
    initial.transfer_id.clone_from(&authorized.transfer);
    if let Some(old) = tail {
        initial.jsonl = Some(old.path.clone());
    }
    let reading = initial.jsonl.clone().ok_or(Error::UnknownProject)?;
    let conversation = hangar_transcript::session_key(&reading);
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
            return Ok(Step::Read(End::Done));
        }
        _ => {}
    }
    let earlier = tail.cloned();
    let gathered = tokio::task::spawn_blocking(move || {
        let created = match closed_start {
            Some(created) => created,
            None => creation(&*host, &home, &key, &initial.provider, since)?,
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
            &*host,
            &home,
            created,
            since,
            earlier.as_ref(),
            closed_size,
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
    let (session, provider, sid) = (row.name.clone(), row.provider.clone(), conversation.clone());
    let (authorized, project, batch, rejected, early) = tokio::task::spawn_blocking(move || {
        let (_, (rejected, early)) = in_scope(&directory, &authorized, Some(&project), |store| {
            let rejected = batch.rejected(&directory)?;
            // Recusado quando ainda cabia mais e cheio depois, o lote não muda de novo: segue para o
            // próximo sem outra chamada, em vez de prender a conversa nele.
            if rejected && batch.full() {
                batch.pass(store, &directory, since, &provider, &sid)?;
                tracing::warn!(
                    code = "memory_summary_rejected",
                    session = session.as_str(),
                    provider = provider.as_str(),
                    again = false,
                    "lote já recusado ficou sem resumo; a conversa segue no próximo"
                );
                return Ok((rejected, None));
            }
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
                review_of(&batch, store, &directory, false)?
            } else {
                None
            };
            Ok((rejected, early))
        })?;
        Ok::<_, Error>((authorized, project, batch, rejected, early))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if rejected && batch.full() {
        return Ok(Step::Read(End::More));
    }
    // Só quem vai chamar o modelo pega a vaga, uma para todas as chamadas desta leitura.
    let mut slot = None;
    if let Some(review) = early {
        slot = st.host.background_slot();
        if slot.is_none() {
            return Ok(Step::Read(End::Busy));
        }
        durable(st, row, settings, &authorized, &project, pending, review, &conversation, now).await?;
    }
    // Cursor perdido no arquivo anterior (regravado sem o evento dele) também é falha de leitura.
    let ready = match (rejected, batch.ready(flush)) {
        (true, _) => false,
        (false, Ok(ready)) => ready,
        (false, Err(error)) => {
            if let Some(old) = tail {
                give_up(st, &life_key, &old.path).await?;
            } else if pending.is_some() {
                // A posição perdida num arquivo já fechado não volta a aparecer.
                return Err(Error::NotFound);
            }
            return Err(error);
        }
    };
    if !ready {
        if let Some(old) = tail {
            finish(st, &life_key, &old.path).await?;
        }
        return Ok(Step::Read(if rejected { End::Refused } else { End::Done }));
    }
    let _slot = match slot.or_else(|| st.host.background_slot()) {
        Some(slot) => slot,
        None => return Ok(Step::Read(End::Busy)),
    };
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
    let session = row.name.clone();
    let committed = conversation.clone();
    let (authorized, project, (end, review)) = tokio::task::spawn_blocking(move || {
        let conversation = committed;
        let (_, outcome) = in_scope(&directory, &authorized, Some(&project), |store| {
            // A contagem vem antes do resumo: gravado o resumo, o cursor avança e o lote não volta
            // para ser contado se a contagem falhar.
            if output.is_ok() {
                batch.record_activity(&directory, now)?;
            }
            let (end, saved) = match output
                .and_then(|text| batch.commit_outcome(store, &provider, &conversation, &text))
            {
                Ok(CommitOutcome::Saved) => (End::More, true),
                // O próximo ciclo segue depois do lote trivial em vez de oferecê-lo de novo.
                Ok(CommitOutcome::Skipped) => {
                    batch.skip(&directory, since, &provider, &conversation)?;
                    (End::More, false)
                }
                Err(Error::Invalid) => {
                    let verdict = batch.reject(&directory)?;
                    tracing::warn!(
                        code = "memory_summary_rejected",
                        session = session.as_str(),
                        provider = provider.as_str(),
                        again = verdict == Rejection::Retry,
                        "resposta do modelo para o resumo recusada"
                    );
                    match verdict {
                        Rejection::Retry => return Err(Error::Unavailable),
                        Rejection::PassOver => {
                            // Só este lote fica de fora. O seguinte sai pela espera: um modelo que só
                            // devolve texto inválido não pode queimar a conversa inteira de uma vez.
                            batch.pass(store, &directory, since, &provider, &conversation)?;
                            return Err(Error::Unavailable);
                        }
                        Rejection::WaitForEvents => (End::Refused, false),
                    }
                }
                Err(error) => return Err(error),
            };
            let review = if batch.review_due(&directory, now, closing)? {
                review_of(&batch, store, &directory, saved)?
            } else {
                None
            };
            Ok((end, review))
        })?;
        Ok::<_, Error>((authorized, project, outcome))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if let Some(review) = review {
        durable(st, row, settings, &authorized, &project, pending, review, &conversation, now).await?;
    }
    if end == End::Refused && let Some(old) = tail {
        finish(st, &life_key, &old.path).await?;
    }
    Ok(Step::Read(end))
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
    host: &dyn Host,
    home: &Path,
    created: f64,
    since: u64,
    tail: Option<&summary::Transcript>,
    until: Option<u64>,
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
    let boundary = read_events(directory, &mut batch, reading, host, home, created, project.resumed, until)?;
    Ok((project, batch, boundary, switched))
}

/// A revisão do lote com a camada Pessoal à mão. A camada que falha não impede a do projeto.
fn review_of(
    batch: &Capture,
    store: &Store,
    directory: &Path,
    with_events: bool,
) -> Result<Option<summary::Review>, Error> {
    let Some(mut review) = batch.review(store, with_events)? else {
        return Ok(None);
    };
    let root = directory.join("memory");
    let attached = layer::open(&root, Layer::Personal).and_then(|personal| review.attach_personal(personal));
    layer::or_left_out(Layer::Personal, &root, attached);
    Ok(Some(review))
}

/// Mostra ao modelo as notas parecidas com as entradas que ele criaria e pede a decisão de novo, para
/// a nota repetida atualizar a antiga. Sem os vetores, sem parecidas ou sem uma segunda resposta que
/// sirva, vale a primeira.
#[allow(clippy::too_many_arguments)]
async fn compare(
    st: &Arc<MemoryState>,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    pending: Option<&pending::Job>,
    mut review: summary::Review,
    first: String,
) -> Result<(summary::Review, String), Error> {
    let texts = review.new_texts(&first);
    if texts.is_empty() {
        return Ok((review, first));
    }
    let Some(vectors) = super::embedding::drafts(st, authorized.generation, &project.id, texts).await else {
        return Ok((review, first));
    };
    let directory = st.hangar_dir.clone();
    let (scope, expected) = (authorized.clone(), project.clone());
    let (mut review, first, again) = tokio::task::spawn_blocking(move || {
        let (_, store) = in_scope(&directory, &scope, Some(&expected), |store| Ok(store.clone()))?;
        // Fora da trava da memória: a varredura dos vetores leva segundos num projeto grande. O índice é
        // um apoio, e avariado a revisão segue como sem ele.
        let similar = summary::Review::similar(&store, vectors).unwrap_or_default();
        if similar.iter().all(Vec::is_empty) {
            return Ok((review, first, false));
        }
        let (_, again) = in_scope(&directory, &scope, Some(&expected), |store| {
            Ok(review.show_similar(store, &first, &similar))
        })?;
        Ok::<_, Error>((review, first, again))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if !again {
        return Ok((review, first));
    }
    let second = generate(st, row, settings, authorized, project, summary::REVIEW_PROMPT, &review.input(), pending).await;
    let chosen = match second {
        Ok(text) if review.usable(&text) => text,
        _ => {
            tracing::info!(code = "memory_review_not_compared", "a revisão seguiu sem a comparação com as notas parecidas");
            review.keep_first();
            first
        }
    };
    Ok((review, chosen))
}

/// Revisão durável: o que a sessão deixa de conhecimento sai daqui, nunca do lote da pausa.
/// Resposta recusada tem nova tentativa limitada; a última fecha a revisão para não pagar a mesma
/// chamada sem fim.
#[allow(clippy::too_many_arguments)]
async fn durable(
    st: &Arc<MemoryState>,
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
    let (review, output) = match output {
        Ok(first) => {
            let (review, chosen) = compare(st, row, settings, authorized, project, pending, review, first).await?;
            revalidate(st, row, authorized, pending).await?;
            (review, Ok(chosen))
        }
        Err(error) => (review, Err(error)),
    };
    let directory = st.hangar_dir.clone();
    let provider = row.provider.clone();
    let conversation = conversation.to_owned();
    let (authorized, project) = (authorized.clone(), project.clone());
    let session = row.name.clone();
    let reason = if output.is_err() { "unusable" } else { "reply" };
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
                        session = session.as_str(),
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
        // Pasta apagada depois do fechamento (worktree descartada): vale o projeto já provado na origem.
        let id = if matches!(scope.cwd.try_exists(), Ok(false)) {
            scope.project.clone()
        } else {
            project::resolve(root, &scope.cwd)?
        };
        let project = Project {
            resumed: settings::resume_since(root, &id),
            id,
        };
        if refusal(dir, root, scope, &project, expected)?.is_some() {
            return Err(Error::UnknownProject);
        }
        let store = project::open_store(root, &project.id, Some(&scope.cwd))?;
        let value = action(&store)?;
        Ok((project, value))
    })
}

fn creation(host: &dyn Host, home: &Path, key: &str, provider: &str, since: u64) -> Result<f64, Error> {
    let spec = host.session_record(home, key)?.ok_or(Error::UnknownProject)?;
    if spec.key != key
        || spec.provider != provider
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
    st: &MemoryState,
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
    let fresh = st
        .host
        .fresh_session(&row.name)
        .await
        .map_err(|()| Error::Unavailable)?
        .ok_or(Error::UnknownProject)?;
    if !same_life(row, &fresh)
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
    st: &Arc<MemoryState>,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    prompt: &str,
    input: &str,
    pending: Option<&pending::Job>,
) -> Result<String, Error> {
    use hangar_account_catalog::Provider;
    let config = st
        .host
        .writer_config()
        .await
        .map_err(|_| call_failed("local", "", CallError::Provider, "configuration_unreadable"))?;
    let writer = match &settings.summary {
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
                // O texto que esta API não aceita ainda pode caber no plano B; sem ele, a recusa conta contra o lote.
                Err(error @ (Error::Unavailable | Error::Invalid)) if settings.summary_fallback.is_some() => {
                    let fb = settings.summary_fallback.as_ref().unwrap();
                    tracing::info!(
                        provider = fb.provider.as_str(),
                        "API de resumo indisponível; usando plano B local pela conta de maior folga"
                    );
                    let result = run_best_harness_account(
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
                    return match result {
                        Err(Error::Unavailable) => Err(error),
                        result => result,
                    };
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
                return Err(call_failed(&row.provider, "", CallError::Provider, "session_cannot_answer").into());
            }
            st.host
                .session_writer(row)
                .map_err(|code| call_failed(&row.provider, "", CallError::Provider, code))?
        }
        SummaryMode::Account { provider, account } => {
            let target = match provider.as_str() {
                "claude" => Provider::Claude,
                "codex" => Provider::Codex,
                _ => return Err(call_failed(provider, "", CallError::Provider, "provider_unsupported").into()),
            };
            if !hangar_core::ids::valid_config_name(account) {
                return Err(call_failed(provider, "", CallError::Provider, "account_invalid").into());
            }
            let chosen = AccountCatalog::new(&st.env)
                .resolve(target, account)
                .map_err(|_| call_failed(provider, "", CallError::Provider, "account_missing"))?;
            st.host
                .account_writer(provider, &chosen.home)
                .map_err(|code| call_failed(provider, "", CallError::Provider, code))?
        }
    };
    // O modelo do modo sessão sai da lista do Claude e não serve a uma sessão do Codex.
    let preferred = match &settings.summary {
        SummaryMode::Session if writer.provider() != "claude" => None,
        _ => settings.summary_model.as_deref(),
    };
    let choice = HarnessChoice::summary(preferred, settings.summary_effort.as_deref());
    // O catálogo pode aguardar uma vaga. A autorização precisa valer na hora do envio.
    let model = choose_harness_model(&config, &*writer, choice.model)
        .await
        .map_err(|code| call_failed(writer.provider(), choice.model.unwrap_or_default(), CallError::Provider, code))?;
    revalidate(st, row, authorized, pending).await?;
    if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed {
        return Err(Error::Disabled);
    }
    let result = writer.run(choice.call(&model, prompt, input)).await;
    Ok(answered(writer.provider(), &model, result)?)
}

#[allow(clippy::too_many_arguments)]
async fn generate_via_api(
    st: &Arc<MemoryState>,
    row: &SessionRow,
    settings: &Settings,
    authorized: &Scope,
    project: &Project,
    config: &WriterConfig,
    prompt: &str,
    input: &str,
    pending: Option<&pending::Job>,
) -> Result<String, Error> {
    // Sem chave ou destino, a conversa espera: `Disabled` fica só para a memória desligada ou em pausa.
    match &settings.summary {
        SummaryMode::DreamApi => {
            let state = st.clone();
            let api_key = tokio::task::spawn_blocking(move || {
                crate::dream::routes::anthropic_api_key(&state)
            })
            .await
            .map_err(|_| Error::Unavailable)?
            .ok_or_else(|| call_failed("anthropic", "", CallError::Provider, "api_key_missing"))?;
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
            Ok(run_anthropic_messages(&api_key, model, prompt, input, SUMMARY_LIMITS).await?)
        }
        SummaryMode::OpenRouter => {
            let state = st.clone();
            let api_key =
                tokio::task::spawn_blocking(move || crate::api_keys::openrouter_key(&state))
                    .await
                    .map_err(|_| Error::Unavailable)?
                    .ok_or_else(|| call_failed("openrouter", "", CallError::Provider, "api_key_missing"))?;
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
            Ok(run_openrouter_chat(&api_key, model, prompt, input, SUMMARY_LIMITS).await?)
        }
        SummaryMode::Api => {
            if settings.api_destination.is_none()
                || settings.api_destination != destination(config).map(|(id, _)| id)
            {
                return Err(call_failed("api", "", CallError::Provider, "destination_changed").into());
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
            Ok(run_external_api(st, &api_cfg, prompt, input, TIMEOUT).await?)
        }
        _ => Err(Error::Disabled),
    }
}

/// Ordena as contas do harness escolhido (`claude` ou `codex`) da maior folga de cota para a menor,
/// descartando contas esgotadas (>= 100%) e sem atrelar a uma única conta fixa.
pub(super) async fn ordered_harness_homes(
    st: &Arc<MemoryState>,
    provider: &str,
) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    // Conta lida como esgotada não volta pelo complemento das contas sem leitura.
    let mut exhausted_paths: Vec<std::path::PathBuf> = Vec::new();
    let now = hangar_core::clock::wall_now();
    if let Some(rows) = st.host.quotas(true).await {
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
        state.host.account_homes(&provider_owned)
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
    st: &Arc<MemoryState>,
    row: &SessionRow,
    authorized: &Scope,
    project: &Project,
    config: &WriterConfig,
    provider: &str,
    choice: HarnessChoice<'_>,
    prompt: &str,
    input: &str,
    pending: Option<&pending::Job>,
) -> Result<String, Error> {
    for home in candidate_homes(st, provider).await? {
        let Some((writer, model)) = account_ready(st, config, provider, &home, choice.model).await else {
            continue;
        };
        revalidate(st, row, authorized, pending).await?;
        if settings::resume_since(&st.hangar_dir.join("memory"), &project.id) != project.resumed {
            return Err(Error::Disabled);
        }
        if let Some(result) = ask_account(&*writer, &model, choice, prompt, input).await {
            return Ok(result?);
        }
    }
    Err(Error::Unavailable)
}

/// As contas a tentar nesta chamada, da maior folga para a menor.
async fn candidate_homes(
    st: &Arc<MemoryState>,
    provider: &str,
) -> Result<Vec<std::path::PathBuf>, CallError> {
    if !matches!(provider, "claude" | "codex") {
        return Err(call_failed(provider, "", CallError::Provider, "provider_unsupported"));
    }
    let mut homes = ordered_harness_homes(st, provider).await;
    homes.truncate(3);
    if homes.is_empty() {
        return Err(call_failed(provider, "", CallError::Provider, "no_account"));
    }
    Ok(homes)
}

/// Quem responde pela conta e o modelo dela; `None` passa para a próxima.
async fn account_ready(
    st: &MemoryState,
    config: &WriterConfig,
    provider: &str,
    home: &Path,
    preferred: Option<&str>,
) -> Option<(Box<dyn Writer>, String)> {
    let failed = |code: &'static str| call_failed(provider, preferred.unwrap_or_default(), CallError::Provider, code);
    let writer = st.host.account_writer(provider, home).map_err(failed).ok()?;
    let model = choose_harness_model(config, &*writer, preferred)
        .await
        .map_err(failed)
        .ok()?;
    Some((writer, model))
}

/// `None` quando a falha é da conta e outra ainda pode responder.
async fn ask_account(
    writer: &dyn Writer,
    model: &str,
    choice: HarnessChoice<'_>,
    prompt: &str,
    input: &str,
) -> Option<Result<String, CallError>> {
    let result = writer.run(choice.call(model, prompt, input)).await;
    // Resposta vazia também passa para a próxima conta.
    let last = matches!(
        &result,
        Err(code) if !matches!(
            *code,
            "dictation_catalog_rate_limited"
                | "dictation_account_busy"
                | "dictation_organization_failed"
                | "dictation_context_unavailable"
        )
    );
    let answer = answered(writer.provider(), model, result);
    (answer.is_ok() || last).then_some(answer)
}

/// Executa um prompt (como a consolidação do Sonho) usando o mesmo provedor, modelo e plano B
/// configurados na Memória (`OpenRouter`, `DreamApi`, `Api` ou `Harness` por maior folga de cota). Quando quem
/// responde é o Claude pela CLI, valem o modelo e o esforço de `dream`.
/// Recebe a configuração que o chamador já leu, para o provedor sair da mesma leitura que decidiu
/// o pagador. Retorna `None` quando a Memória está em modo `Manual` ou `Session`.
pub(crate) async fn run_configured_prompt(
    st: &Arc<MemoryState>,
    settings: &Settings,
    dream: &hangar_dream::config::Config,
    system_prompt: &str,
    input: &str,
) -> Option<Result<String, CallError>> {
    let config = match st.host.writer_config().await {
        Ok(cfg) => cfg,
        Err(_) => return Some(Err(call_failed("local", "", CallError::Provider, "configuration_unreadable"))),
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
                    run_anthropic_messages(&api_key, model, system_prompt, input, DREAM_LIMITS).await
                }
                _ => Err(call_failed("anthropic", "", CallError::Provider, "api_key_missing")),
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
                    run_openrouter_chat(&api_key, model, system_prompt, input, DREAM_LIMITS).await
                }
                _ => Err(call_failed("openrouter", "", CallError::Provider, "api_key_missing")),
            }
        }
        // Destino trocado não recebe o texto; o plano B local continua valendo.
        SummaryMode::Api
            if settings.api_destination.is_none()
                || settings.api_destination != destination(&config).map(|(id, _)| id) =>
        {
            Err(call_failed("api", "", CallError::Provider, "destination_changed"))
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
            run_external_api(st, &api_cfg, system_prompt, input, DREAM_TIMEOUT).await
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
                "claude" => hangar_account_catalog::Provider::Claude,
                "codex" => hangar_account_catalog::Provider::Codex,
                _ => return Some(Err(call_failed(provider, "", CallError::Provider, "provider_unsupported"))),
            };
            let Ok(chosen) = AccountCatalog::new(&st.env).resolve(target, account) else {
                return Some(Err(call_failed(provider, "", CallError::Provider, "account_missing")));
            };
            let choice = HarnessChoice::dream(provider, dream, settings.summary_model.as_deref());
            let Some((writer, model)) =
                account_ready(st, &config, provider, &chosen.home, choice.model).await
            else {
                return Some(Err(CallError::Provider));
            };
            return Some(
                ask_account(&*writer, &model, choice, system_prompt, input)
                    .await
                    .unwrap_or(Err(CallError::Provider)),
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
    st: &Arc<MemoryState>,
    config: &WriterConfig,
    provider: &str,
    choice: HarnessChoice<'_>,
    system_prompt: &str,
    input: &str,
) -> Result<String, CallError> {
    for home in candidate_homes(st, provider).await? {
        let Some((writer, model)) = account_ready(st, config, provider, &home, choice.model).await else {
            continue;
        };
        if let Some(result) = ask_account(&*writer, &model, choice, system_prompt, input).await {
            return result;
        }
    }
    Err(CallError::Provider)
}

async fn choose_harness_model(
    config: &WriterConfig,
    writer: &dyn Writer,
    preferred: Option<&str>,
) -> Result<String, &'static str> {
    let preferred = preferred.map(str::trim).filter(|m| !m.is_empty());
    if let Ok(models) = writer.models().await {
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
            let pinned = writer.provider() == "claude" && lower.starts_with("claude-");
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
            if writer.provider() == "claude" {
                return Ok(pref.to_owned());
            }
            // Modelo escolhido fora do catálogo desta conta: outra conta tenta, sem trocar o modelo.
            return Err("dictation_model_unavailable");
        } else {
            // Sem modelo escolhido, prioriza variante leve para não consumir cota de Opus à toa.
            let needle = if writer.provider() == "claude" {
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
    writer.default_model(config).await
}

/// Espera após recusa de saldo ou autenticação na API externa de resumo, evitando bater a cada
/// nova conversa numa conta sem crédito e saturar o log enquanto o plano B local assume.
const API_REFUSAL_COOLDOWN: Duration = Duration::from_secs(30 * 60);
/// Recusas seguidas do próprio pedido antes de pausar o destino.
const REQUEST_REFUSAL_LIMIT: u8 = 3;
/// Repetir não conserta um pedido recusado: uma tentativa por dia basta para notar que o provedor mudou.
const REQUEST_REFUSAL_COOLDOWN: Duration = Duration::from_secs(24 * 60 * 60);
/// Teto do corpo de erro lido só para classificar a recusa sem guardar texto livre.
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
        _ => (llm_request::refusal(status, body) == Some(llm_request::BILLING)).then_some(ApiRefusal::Billing),
    }
}

#[derive(Default)]
struct ApiCooldown {
    until: HashMap<(&'static str, String), Duration>,
    /// Recusas seguidas do pedido por destino; a resposta zera.
    refused: HashMap<(&'static str, String), Refusals>,
}

#[derive(Default)]
struct Refusals {
    count: u8,
    /// O destino já respondeu a um pedido igual a este fora o texto.
    answered: bool,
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

    /// `true` quando a culpa é do texto: sem motivo conhecido, num destino que já respondeu a um pedido igual, senão uma
    /// conversa só pausaria todas.
    fn request_refused(&mut self, provider: &'static str, request: &str, reason: &str, now: Duration) -> bool {
        let refusals = self.refused.entry((provider, request.to_owned())).or_default();
        if reason == llm_request::REQUEST_INVALID && refusals.answered {
            return true;
        }
        refusals.count = refusals.count.saturating_add(1);
        if refusals.count >= REQUEST_REFUSAL_LIMIT {
            self.until.insert((provider, request.to_owned()), now + REQUEST_REFUSAL_COOLDOWN);
        }
        false
    }

    fn accepted(&mut self, provider: &'static str, request: &str) {
        self.refused.insert((provider, request.to_owned()), Refusals { count: 0, answered: true });
    }
}

fn api_cooldown() -> &'static Mutex<ApiCooldown> {
    static COOLDOWN: OnceLock<Mutex<ApiCooldown>> = OnceLock::new();
    COOLDOWN.get_or_init(Default::default)
}

fn api_key_hash(api_key: &str) -> String {
    hangar_core::ids::sha256_hex(api_key.as_bytes())
}

/// Para onde um pedido vai. A falta de saldo ou de login vale para a chave; a recusa do pedido, só para os que saem
/// iguais fora o texto: corrigir o modelo, o esforço ou outro campo tenta na hora, e o Sonho não para o resumo.
struct Destination {
    provider: &'static str,
    key_hash: String,
    request: String,
}

impl Destination {
    fn new(provider: &'static str, api_key: &str, body: &Value) -> Self {
        let mut shape = body.clone();
        if let Some(fields) = shape.as_object_mut() {
            fields.retain(|name, _| name != "messages" && name != "system");
        }
        let key_hash = api_key_hash(api_key);
        let request = format!("{key_hash}:{shape}");
        Self { provider, key_hash, request }
    }

    fn cooldown() -> std::sync::MutexGuard<'static, ApiCooldown> {
        api_cooldown().lock().unwrap_or_else(|e| e.into_inner())
    }

    fn paused(&self) -> bool {
        let (guard, now) = (Self::cooldown(), uptime());
        guard.is_paused(self.provider, &self.key_hash, now) || guard.is_paused(self.provider, &self.request, now)
    }

    fn accepted(&self) {
        Self::cooldown().accepted(self.provider, &self.request);
    }

    /// Classifica a recusa e pausa o que repetir não resolve.
    fn refused(&self, status: u16, body: &[u8]) -> Option<Failure> {
        if let Some(refusal) = classify_api_refusal(self.provider, status, body) {
            api_pause(self.provider, self.key_hash.clone());
            return Some((CallError::Provider, refusal.as_str()));
        }
        llm_request::refusal(status, body).map(|reason| self.request_refused(reason))
    }

    fn request_refused(&self, reason: &'static str) -> Failure {
        let content = reason == llm_request::PROMPT_TOO_LONG
            || Self::cooldown().request_refused(self.provider, &self.request, reason, uptime());
        (if content { CallError::Refused } else { CallError::Provider }, reason)
    }
}

fn api_pause(provider: &'static str, key_hash: String) {
    let mut guard = api_cooldown().lock().unwrap_or_else(|e| e.into_inner());
    guard.pause(provider, key_hash, uptime());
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

/// Por que uma chamada não trouxe texto que sirva.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CallError {
    /// Rede, cota, login, recusa do servidor ou corpo sem texto: outra hora pode dar certo.
    Provider,
    /// O teto de tokens cortou a resposta.
    Cut,
    /// O modelo se recusou a responder a este conteúdo, ou ele não cabe no modelo.
    Refused,
}

impl From<CallError> for Error {
    // Só o que o modelo respondeu conta contra o lote; a falha do provedor o deixa para depois.
    fn from(error: CallError) -> Self {
        match error {
            CallError::Provider => Self::Unavailable,
            CallError::Cut | CallError::Refused => Self::Invalid,
        }
    }
}

/// A falha e o motivo que vai ao diário.
type Failure = (CallError, &'static str);

const REPLY_CUT: Failure = (CallError::Cut, "reply_cut");
const REPLY_REFUSED: Failure = (CallError::Refused, "reply_refused");
const PROVIDER_ERROR: Failure = (CallError::Provider, "provider_error");
const BODY_UNREADABLE: Failure = (CallError::Provider, "body_unreadable");
const EMPTY_TEXT: Failure = (CallError::Provider, "empty_text");

/// Registra a tentativa que falhou, sem conteúdo nem chave.
fn record_failure(provider: &str, model: &str, status: Option<u16>, reason: &'static str) {
    let cause = hangar_core::warn_cause::WarnCause::new(reason);
    tracing::warn!(
        code = "memory_provider_failed",
        provider,
        model,
        cause = &cause as &dyn std::error::Error,
        status,
        reason,
        "o provedor não devolveu uma resposta que sirva à memória"
    );
}

fn call_failed(provider: &str, model: &str, error: CallError, reason: &'static str) -> CallError {
    record_failure(provider, model, None, reason);
    error
}

/// Texto vazio também é falha do provedor.
fn filled(text: String) -> Result<String, Failure> {
    if text.trim().is_empty() { Err(EMPTY_TEXT) } else { Ok(text) }
}

/// Resultado da CLI ou da API do Ditado.
fn answered(
    provider: &str,
    model: &str,
    result: Result<String, &'static str>,
) -> Result<String, CallError> {
    result
        .map_err(|code| (CallError::Provider, code))
        .and_then(filled)
        .map_err(|(error, reason)| call_failed(provider, model, error, reason))
}

fn unreachable_failure(error: &reqwest::Error) -> Failure {
    (CallError::Provider, if error.is_timeout() { "timeout" } else { "unreachable" })
}

async fn record_api_error(
    destination: &Destination,
    model: &str,
    response: reqwest::Response,
) -> CallError {
    let status = response.status().as_u16();
    let err_body = read_error_prefix(response).await;
    let (error, reason) =
        destination.refused(status, &err_body).unwrap_or((CallError::Provider, "http_error"));
    record_failure(destination.provider, model, Some(status), reason);
    error
}

fn anthropic_text(body: &[u8]) -> Result<String, Failure> {
    let parsed: Value = serde_json::from_slice(body).map_err(|_| BODY_UNREADABLE)?;
    match parsed["stop_reason"].as_str() {
        Some("max_tokens") => return Err(REPLY_CUT),
        Some("refusal") => return Err(REPLY_REFUSED),
        _ => {}
    }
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
    filled(text)
}

fn openrouter_text(body: &[u8]) -> Result<String, Failure> {
    let parsed: Value = serde_json::from_slice(body).map_err(|_| BODY_UNREADABLE)?;
    let choice = &parsed["choices"][0];
    // O OpenRouter também devolve o erro do provedor com HTTP 200.
    if !parsed["error"].is_null() || !choice["error"].is_null() {
        return Err(PROVIDER_ERROR);
    }
    match choice["finish_reason"].as_str() {
        Some("length") => return Err(REPLY_CUT),
        Some("content_filter") => return Err(REPLY_REFUSED),
        Some("error") => return Err(PROVIDER_ERROR),
        _ => {}
    }
    let text = choice["message"]["content"].as_str().unwrap_or_default();
    filled(text.to_owned())
}

/// Status da recusa que veio no corpo de um HTTP 200.
fn status_in_body(body: &[u8]) -> Option<u16> {
    let parsed: Value = serde_json::from_slice(body).ok()?;
    u16::try_from(parsed["error"]["code"].as_u64()?).ok()
}

/// Sem `temperature`, `top_p` nem `top_k`: o Claude novo recusa o pedido que os traz.
fn anthropic_body(model: &str, system_prompt: &str, input: &str, max_tokens: u32) -> Value {
    json!({
        "model": model,
        "max_tokens": max_tokens,
        "system": system_prompt,
        "messages": [{"role": "user", "content": input}],
    })
}

/// A API do Ditado, com a mesma pausa das outras quando ela recusa o pedido.
async fn run_external_api(
    st: &Arc<MemoryState>,
    config: &WriterConfig,
    system_prompt: &str,
    input: &str,
    timeout: Duration,
) -> Result<String, CallError> {
    let model = config.llm_model.as_str();
    let shape = json!({"url": config.llm_base_url, "model": model, "effort": config.llm_reasoning_effort});
    // O endereço entra com a chave: o servidor local novo pode usar a mesma do que ficou sem saldo.
    let destination = Destination::new("api", &format!("{}\n{}", config.llm_base_url, config.llm_api_key), &shape);
    if destination.paused() {
        return Err(CallError::Provider);
    }
    let result = st.host.external_prompt(config, system_prompt, input, timeout).await;
    match result {
        Ok(_) => destination.accepted(),
        Err(llm_request::BILLING) => api_pause(destination.provider, destination.key_hash),
        Err(
            reason @ (llm_request::PROMPT_TOO_LONG
            | llm_request::MODEL_NOT_FOUND
            | llm_request::PARAMETER_REFUSED
            | llm_request::REQUEST_INVALID),
        ) => {
            let (error, reason) = destination.request_refused(reason);
            return Err(call_failed("api", model, error, reason));
        }
        Err(_) => {}
    }
    answered("api", model, result)
}

async fn run_anthropic_messages(
    api_key: &str,
    model: &str,
    system_prompt: &str,
    input: &str,
    limits: ApiLimits,
) -> Result<String, CallError> {
    let body = anthropic_body(model, system_prompt, input, limits.max_tokens);
    let destination = Destination::new("anthropic", api_key, &body);
    // A recusa que pausou o destino já foi registrada.
    if destination.paused() {
        return Err(CallError::Provider);
    }
    let failed = |(error, reason): Failure| call_failed("anthropic", model, error, reason);
    let client = hangar_core::net::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(limits.timeout)
        .build()
        .map_err(|_| failed((CallError::Provider, "client_unavailable")))?;
    let response = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .header("user-agent", "hangar/1.0")
        .body(body.to_string())
        .send()
        .await
        .map_err(|error| failed(unreachable_failure(&error)))?;
    if !response.status().is_success() {
        return Err(record_api_error(&destination, model, response).await);
    }
    destination.accepted();
    let bytes = response
        .bytes()
        .await
        .map_err(|error| failed(unreachable_failure(&error)))?;
    anthropic_text(&bytes).map_err(failed)
}

async fn run_openrouter_chat(
    api_key: &str,
    model: &str,
    system_prompt: &str,
    input: &str,
    limits: ApiLimits,
) -> Result<String, CallError> {
    openrouter_chat(api_key, model, system_prompt, input, limits, "throughput", serde_json::Map::new()).await.text
}

/// Quanto o OpenRouter disse que a chamada custou. Sem o valor, uma conta por cima pelos tokens: o teto do mês não
/// pode depender de um campo que não veio.
fn openrouter_cost(body: &[u8]) -> f64 {
    let usage = serde_json::from_slice::<Value>(body).map(|mut v| v["usage"].take()).unwrap_or_default();
    usage["cost"].as_f64().filter(|c| c.is_finite() && *c >= 0.).unwrap_or_else(|| {
        let tokens = |key: &str| usage[key].as_f64().unwrap_or_default();
        (tokens("prompt_tokens") * 1. + tokens("completion_tokens") * 5.) / 1e6
    })
}

/// Resposta de uma chamada, com o que ela custou em dólar: a cortada e a recusada também são cobradas.
pub(super) struct Reply { pub(super) text: Result<String, CallError>, pub(super) cost_usd: f64 }

impl From<Result<String, CallError>> for Reply {
    fn from(text: Result<String, CallError>) -> Self { Self { text, cost_usd: 0. } }
}

/// Se quem anota usa conta de assinatura. O gasto da API não chega aqui, e o teto do mês não a seguraria.
pub(super) fn writer_on_account(mode: &SummaryMode) -> bool {
    matches!(mode, SummaryMode::Harness { .. } | SummaryMode::Account { .. })
}

/// A análise dos hábitos.
pub(super) async fn run_habits_prompt(
    st: &Arc<MemoryState>,
    settings: &Settings,
    engine: &hangar_memory::habits::files::Engine,
    prompt: &str,
    input: &str,
) -> Reply {
    use hangar_memory::habits::files::Engine;
    match engine {
        Engine::OpenRouter { model } => {
            let state = st.clone();
            let Some(key) = tokio::task::spawn_blocking(move || crate::api_keys::openrouter_key(&state)).await.ok().flatten() else {
                return Err(call_failed("openrouter", model, CallError::Provider, "api_key_missing")).into();
            };
            let mut extra = serde_json::Map::from_iter([
                ("response_format".into(), json!({"type": "json_object"})),
                ("usage".into(), json!({"include": true})),
            ]);
            // Raciocínio é cobrado como saída, e há modelo que recusa o pedido de desligá-lo.
            if model.contains("deepseek") {
                extra.insert("reasoning".into(), json!({"enabled": false}));
            }
            // Trabalho de fundo: ninguém espera a resposta, então vale o provedor mais barato.
            openrouter_chat(&key, model, prompt, input, HABITS_LIMITS, "price", extra).await
        }
        Engine::Claude => {
            let Ok(config) = st.host.writer_config().await else {
                return Err(call_failed("local", "", CallError::Provider, "configuration_unreadable")).into();
            };
            let choice = HarnessChoice { model: Some(DEFAULT_CLAUDE_ACCOUNT_MODEL), effort: None, timeout: HABITS_LIMITS.timeout };
            run_best_harness_prompt(st, &config, "claude", choice, prompt, input).await.into()
        }
        Engine::Writer if !writer_on_account(&settings.summary) => Err(call_failed("local", "", CallError::Provider, "writer_paid")).into(),
        Engine::Writer => {
            let dream = hangar_dream::config::Config::default();
            run_configured_prompt(st, settings, &dream, prompt, input).await
                .unwrap_or_else(|| Err(call_failed("local", "", CallError::Provider, "writer_missing")))
                .into()
        }
    }
}

fn openrouter_body(
    model: &str,
    system_prompt: &str,
    input: &str,
    max_tokens: u32,
    sort: &str,
    extra: serde_json::Map<String, Value>,
) -> Value {
    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": input}
        ],
    });
    if llm_request::accepts_temperature(model) {
        body["temperature"] = json!(0);
    }
    if !model.contains(':') {
        body["provider"] = json!({"sort": sort});
    }
    if let Some(fields) = body.as_object_mut() {
        fields.extend(extra);
    }
    body
}

async fn openrouter_chat(
    api_key: &str,
    model: &str,
    system_prompt: &str,
    input: &str,
    limits: ApiLimits,
    sort: &str,
    extra: serde_json::Map<String, Value>,
) -> Reply {
    let body = openrouter_body(model, system_prompt, input, limits.max_tokens, sort, extra);
    let destination = Destination::new("openrouter", api_key, &body);
    if destination.paused() {
        return Err(CallError::Provider).into();
    }
    let failed = |(error, reason): Failure| call_failed("openrouter", model, error, reason);
    let Ok(client) = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).timeout(limits.timeout).build() else {
        return Err(failed((CallError::Provider, "client_unavailable"))).into();
    };
    let response = match client
        .post("https://openrouter.ai/api/v1/chat/completions")
        .bearer_auth(api_key)
        .header("content-type", "application/json")
        .header("user-agent", "hangar/1.0")
        .body(body.to_string())
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => return Err(failed(unreachable_failure(&error))).into(),
    };
    if !response.status().is_success() {
        return Err(record_api_error(&destination, model, response).await).into();
    }
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(error) => return Err(failed(unreachable_failure(&error))).into(),
    };
    let text = openrouter_text(&bytes);
    if matches!(text, Ok(_) | Err(REPLY_CUT | REPLY_REFUSED)) {
        destination.accepted();
    }
    let refusal = status_in_body(&bytes).and_then(|status| destination.refused(status, &bytes));
    let text = text.map_err(|failure| failed(refusal.unwrap_or(failure)));
    Reply { text, cost_usd: openrouter_cost(&bytes) }
}

#[cfg(test)]
thread_local! {
    /// Bytes de transcript lidos por `scan` nesta thread.
    static READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Uma linha com evento e de onde relê-la: uma janela do filtro do `--resume` antes. O filtro precisa dos
/// originais para descartar as cópias, e o Pi só entrega a pergunta ao ler a linha seguinte.
#[derive(Clone, Copy)]
struct Line {
    at: u64,
    from: u64,
}

struct Reading {
    /// Tamanho do arquivo no fechamento: o que vem depois só serve para achar a posição já resumida.
    until: Option<u64>,
    prefixes: Vec<String>,
    since: f64,
    resumed: u64,
    internal: bool,
    /// Compactação vista antes do começo desta leitura e as vistas nela, pela linha.
    boundary: bool,
    compacted: Vec<(u64, bool)>,
    /// Linha em que a posição já resumida apareceu.
    found: Option<Line>,
    /// Linha de cada evento que entrou no lote e quantos havia antes dele.
    marks: Vec<(u64, usize)>,
    /// De onde reler o último evento do lote.
    last: Option<u64>,
    /// Onde a leitura anterior parou: os eventos antes daqui já foram vistos.
    done: Line,
    line: Line,
    /// Linhas da última janela e a última que ficou antes dela.
    recent: std::collections::VecDeque<(f64, Line)>,
    anchor: Line,
}

impl Reading {
    fn new(prefixes: Vec<String>, since: f64, resumed: u64, until: Option<u64>, done: Line) -> Self {
        Self {
            until,
            prefixes,
            since,
            resumed,
            internal: false,
            boundary: false,
            compacted: Vec::new(),
            found: None,
            marks: Vec::new(),
            last: None,
            done,
            line: Line { at: u64::MAX, from: done.from },
            recent: Default::default(),
            anchor: Line { at: done.from, from: done.from },
        }
    }

    fn observe(&mut self, batch: &mut Capture, ts: f64, clock: f64, event: hangar_api::chat::ChatEvent) {
        if !ts.is_finite() || event.queued_ts.is_some() {
            return;
        }
        if let Some(at) = event.offset {
            while self.recent.front().is_some_and(|(old, _)| *old < clock - history::REWRITE_WINDOW_S) {
                self.anchor = self.recent.pop_front().map_or(self.anchor, |(_, line)| line);
            }
            // Dois eventos da mesma linha se releem do mesmo ponto, também quando o primeiro já saiu da janela.
            if self.line.at != at {
                self.line = Line { at, from: self.anchor.at };
            }
            self.recent.push_back((ts, self.line));
            if at < self.done.at {
                return;
            }
        }
        // Evento sem linha própria sai do que ainda não terminou: nunca fica como já lido.
        let line = Line { at: event.offset.unwrap_or(u64::MAX), from: self.line.from };
        let (waiting, before) = (batch.waiting(), batch.count());
        self.see(batch, ts, line.at, &event);
        if waiting && !batch.waiting() {
            self.found = Some(line);
        }
        if batch.count() > before {
            self.marks.push((line.at, before));
            self.last = Some(line.from);
        }
    }

    fn see(&mut self, batch: &mut Capture, ts: f64, at: u64, event: &hangar_api::chat::ChatEvent) {
        // Antes do início da captura, durante a pausa ou depois do fechamento, o evento só serve para
        // achar a posição já resumida; o texto dele não vai ao resumidor.
        let after_close = self.until.zip(event.offset).is_some_and(|(until, at)| at >= until);
        if after_close
            || ts < self.since
            || (self.resumed > 0 && ts.floor() <= self.resumed as f64)
        {
            batch.skip_paused(&event.id);
            return;
        }
        let Some(text) = event.text.as_deref() else {
            return;
        };
        let role = match event.kind {
            ChatKind::Notice if text == "compacted" => {
                self.compacted.push((at, batch.has_events()));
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

    /// A última compactação antes de `line` encerrou uma conversa com lote.
    fn boundary_before(&self, line: u64) -> bool {
        self.compacted.iter().rev().find(|(at, _)| *at < line).map_or(self.boundary, |(_, ended)| *ended)
    }

    fn boundary(&self) -> bool {
        self.compacted.last().map_or(self.boundary, |(_, ended)| *ended)
    }

    /// Até onde a próxima leitura pode dar por lido. Reler a janela anterior não faz o ponto voltar.
    fn stop(&self) -> Line {
        if self.anchor.at > self.done.at { self.anchor } else { self.done }
    }

    /// O que a próxima leitura não refaz.
    fn progress(self, batch: &Capture, cursor: Option<String>, position: Position) -> Progress {
        let at = position.at;
        let passed = self.found.map_or(!batch.waiting(), |line| line.at < at);
        let count = self.marks.iter().find(|(line, _)| *line >= at).map_or(batch.count(), |(_, before)| *before);
        Progress {
            key: batch.key().to_owned(),
            cursor,
            since: self.since,
            resumed: self.resumed,
            from: self.stop().from,
            kept: passed.then(|| batch.keep(count)),
            missing: batch.waiting(),
            boundary: self.boundary_before(at),
            next: batch.last().map(str::to_owned).zip(self.last),
            position,
        }
    }
}

/// Lê até o fim do arquivo ou até o lote encher: o que vem depois dele é da volta seguinte.
fn scan(batch: &mut Capture, request: &history::HistoryRequest, reading: &mut Reading) -> Result<(), Error> {
    let from = reading.done.from;
    let _end = history::each_dated_event(request, from, |ts, clock, event| {
        reading.observe(batch, ts, clock, event);
        !batch.full() && !reading.internal
    })?;
    #[cfg(test)]
    READ.with(|total| total.set(total.get() + _end - from));
    Ok(())
}

// O horário de certas mensagens do Codex está na linha do rollout e não no ChatEvent.
#[allow(clippy::too_many_arguments)]
fn read_events(
    directory: &Path,
    batch: &mut Capture,
    row: &SessionRow,
    host: &dyn Host,
    home: &Path,
    since: f64,
    resumed: u64,
    until: Option<u64>,
) -> Result<bool, Error> {
    const START: Line = Line { at: 0, from: 0 };
    let info = transcript_info(row);
    let new = |until, done| Reading::new(host.internal_prefixes(), since, resumed, until, done);
    if row.transfer_id.is_some() {
        let events = host.published_history(home, &row.name, &info)?.ok_or(Error::UnknownProject)?;
        // O histórico composto junta arquivos, e a posição nele não é a do arquivo fechado.
        let mut reading = new(None, START);
        for event in events {
            let ts = event.ts.unwrap_or(since);
            reading.observe(batch, ts, ts, event);
        }
        return if reading.internal { Err(Error::NotFound) } else { Ok(reading.boundary()) };
    }
    let request = info.history_request(None).ok_or(Error::NotFound)?;
    let file = request.jsonl.as_path();
    let key = batch.key().to_owned();
    let cursor = batch.cursor().map(str::to_owned);
    let mut searched = false;
    let mut reading = match (progress::of(file, &key), &cursor) {
        // Lendo até o fechamento, o lote guardado poderia ter o que veio depois dele.
        (Some(known), _) if until.is_none() && known.cursor == cursor && known.since == since && known.resumed == resumed => {
            searched = known.missing;
            if let Some(kept) = known.kept {
                batch.restore(kept);
            }
            let mut reading = new(until, Line { at: known.position.at, from: known.from });
            reading.boundary = known.boundary;
            reading.last = known.next.map(|(_, from)| from);
            reading
        }
        (known, Some(cursor)) => {
            let from = known
                .and_then(|known| known.next)
                .filter(|(next, _)| next == cursor)
                .map(|(_, from)| from)
                .or_else(|| Position::read(directory, &key).filter(|saved| saved.holds(file)).map(|saved| saved.at))
                .unwrap_or(0);
            new(until, Line { at: from, from })
        }
        _ => new(until, START),
    };
    let from = reading.done.from;
    scan(batch, &request, &mut reading)?;
    // A posição já não está depois do ponto lembrado: procura no arquivo inteiro.
    if from > 0 && batch.waiting() && !searched {
        reading = new(until, START);
        scan(batch, &request, &mut reading)?;
    }
    let saved = match reading.found {
        Some(line) => Position::new(file, line.from).map_err(Error::from).and_then(|found| found.save(directory, &key)),
        None if batch.waiting() => Position::remove(directory, &key),
        None => Ok(()),
    };
    // Sem a posição no disco, só o reinício custa mais: a leitura vale do mesmo jeito.
    if let Err(error) = saved {
        tracing::warn!(code = "memory_position_unsaved", %error, "posição da leitura do resumo não foi gravada");
    }
    let (internal, boundary) = (reading.internal, reading.boundary());
    if until.is_none() {
        match Position::new(file, reading.stop().at) {
            Ok(position) => progress::set(request.jsonl.clone(), reading.progress(batch, cursor, position)),
            Err(_) => progress::forget(file),
        }
    }
    // Conversa do próprio Hangar: nunca haverá o que ler nela.
    if internal {
        return Err(Error::NotFound);
    }
    Ok(boundary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::testing::TestHost;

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
    fn memory_summary_only_a_reply_of_the_model_counts_against_the_batch() {
        for code in [
            "dictation_api_invalid_response",
            "dictation_organization_failed",
            "dictation_api_rate_limited",
        ] {
            let failed = answered("claude", "haiku", Err(code)).unwrap_err();
            assert_eq!(failed, CallError::Provider, "{code}");
            assert!(matches!(Error::from(failed), Error::Unavailable), "{code}");
        }
        assert_eq!(answered("api", "modelo", Ok(" \n".into())), Err(CallError::Provider));
        // O texto que o modelo devolveu segue para a validação do lote, mesmo que não preste.
        assert_eq!(answered("api", "modelo", Ok("não é json".into())).unwrap(), "não é json");
        assert!(matches!(Error::from(CallError::Cut), Error::Invalid));
        assert!(matches!(Error::from(CallError::Refused), Error::Invalid));
    }

    #[test]
    fn a_success_status_without_text_is_a_provider_failure_and_a_cut_reply_is_told_apart() {
        let anthropic = |value: Value| anthropic_text(value.to_string().as_bytes());
        let openrouter = |value: Value| openrouter_text(value.to_string().as_bytes());
        let blocks = json!([{"type":"text","text":"parte"}]);
        assert_eq!(
            anthropic(json!({"stop_reason":"end_turn","content":blocks})).unwrap(),
            "parte"
        );
        assert_eq!(anthropic(json!({"stop_reason":"max_tokens","content":blocks})), Err(REPLY_CUT));
        assert_eq!(anthropic(json!({"stop_reason":"refusal","content":[]})), Err(REPLY_REFUSED));
        assert_eq!(anthropic(json!({"stop_reason":"end_turn","content":[]})), Err(EMPTY_TEXT));
        assert_eq!(anthropic_text(b"<html>"), Err(BODY_UNREADABLE));
        let choice = |finish: &str, text: &str| {
            json!({"choices":[{"finish_reason":finish,"message":{"content":text}}]})
        };
        assert_eq!(openrouter(choice("stop", "inteira")).unwrap(), "inteira");
        // O raciocínio pode gastar o teto inteiro antes do texto.
        assert_eq!(openrouter(choice("length", "")), Err(REPLY_CUT));
        assert_eq!(openrouter(choice("error", "meia")), Err(PROVIDER_ERROR));
        assert_eq!(openrouter(choice("stop", "")), Err(EMPTY_TEXT));
        assert_eq!(
            openrouter(json!({"error":{"code":502,"message":"upstream"}})),
            Err(PROVIDER_ERROR)
        );
        assert_eq!(openrouter_text(b""), Err(BODY_UNREADABLE));
        assert_eq!((REPLY_CUT.0, REPLY_REFUSED.0), (CallError::Cut, CallError::Refused));
        assert_eq!((PROVIDER_ERROR.0, EMPTY_TEXT.0), (CallError::Provider, CallError::Provider));
        // Falta de saldo que veio com HTTP 200 pausa a chave como a do status 402.
        assert_eq!(status_in_body(br#"{"error":{"code":402,"message":"Insufficient credits"}}"#), Some(402));
        assert_eq!(status_in_body(br#"{"choices":[]}"#), None);
        assert_eq!(Destination::new("openrouter", "corpo-502", &json!({})).refused(502, b"{}"), None);
    }

    #[test]
    fn requests_carry_no_sampling_field_the_new_claude_refuses() {
        let options = model_options(None, Vec::new());
        let ids = |kind: &str| -> Vec<String> {
            options[kind].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_owned()).collect()
        };
        assert!(ids("dream_api").contains(&DEFAULT_ANTHROPIC_MODEL.to_owned()));
        for model in ids("dream_api") {
            let body = anthropic_body(&model, "sistema", "texto", 10);
            assert_eq!((&body["model"], &body["max_tokens"]), (&json!(model), &json!(10)));
            for field in ["temperature", "top_p", "top_k"] {
                assert!(body.get(field).is_none(), "{model}: {field}");
            }
        }
        let openrouter = |model: &str| openrouter_body(model, "sistema", "texto", 10, "price", Default::default());
        assert!(openrouter(DEFAULT_OPENROUTER_MODEL).get("temperature").is_none());
        assert_eq!(openrouter("google/gemini-3.8-flash")["temperature"], 0);
    }

    #[test]
    fn a_permanent_refusal_pauses_only_the_same_request_and_reports_a_closed_reason() {
        let deprecated = br#"{"type":"error","error":{"message":"`temperature` is deprecated for this model."}}"#;
        let to = |key: &str, model: &str, max_tokens: u32| Destination::new("anthropic", key, &anthropic_body(model, "s", "texto", max_tokens));
        let refused = to("chave-recusa", "novo", 10);
        for _ in 0..REQUEST_REFUSAL_LIMIT {
            assert!(!refused.paused());
            assert_eq!(refused.refused(400, deprecated), Some((CallError::Provider, "parameter_refused")));
        }
        assert!(to("chave-recusa", "novo", 10).paused());
        for other in [to("chave-recusa", "outro", 10), to("outra-chave", "novo", 10), to("chave-recusa", "novo", 20)] {
            assert!(!other.paused());
        }
        // O texto que não cabe é do lote, não do destino.
        let long = to("chave-longa", "novo", 10);
        for _ in 0..=REQUEST_REFUSAL_LIMIT {
            assert_eq!(long.refused(413, b""), Some((CallError::Refused, "prompt_too_long")));
        }
        assert!(!long.paused());
    }

    #[test]
    fn one_conversation_refused_without_a_known_reason_does_not_pause_the_others() {
        let destination = Destination::new("anthropic", "chave-conversa", &json!({"model": "m"}));
        destination.accepted();
        for _ in 0..=REQUEST_REFUSAL_LIMIT {
            assert_eq!(destination.refused(400, b"{}"), Some((CallError::Refused, "request_invalid")));
        }
        assert!(!destination.paused());
        // Quem nunca respondeu não prova que o problema é o texto: o lote fica guardado e o destino pausa.
        let unproven = Destination::new("anthropic", "chave-conversa", &json!({"model": "outro"}));
        for _ in 0..REQUEST_REFUSAL_LIMIT {
            assert_eq!(unproven.refused(400, b"{}"), Some((CallError::Provider, "request_invalid")));
        }
        assert!(unproven.paused());
    }

    #[test]
    fn a_refused_request_is_probed_once_per_window_and_an_accepted_one_clears_the_count() {
        let mut cooldown = ApiCooldown::default();
        let refuse = |cooldown: &mut ApiCooldown, now| cooldown.request_refused("anthropic", "k:m", "parameter_refused", now);
        let t = Duration::ZERO;
        refuse(&mut cooldown, t);
        refuse(&mut cooldown, t);
        cooldown.accepted("anthropic", "k:m");
        refuse(&mut cooldown, t);
        refuse(&mut cooldown, t);
        assert!(!cooldown.is_paused("anthropic", "k:m", t));
        refuse(&mut cooldown, t);
        assert!(cooldown.is_paused("anthropic", "k:m", t + REQUEST_REFUSAL_COOLDOWN - Duration::from_secs(1)));
        let next = t + REQUEST_REFUSAL_COOLDOWN;
        assert!(!cooldown.is_paused("anthropic", "k:m", next));
        // Continua recusado: uma tentativa só e pausa de novo.
        refuse(&mut cooldown, next);
        assert!(cooldown.is_paused("anthropic", "k:m", next));
    }

    #[test]
    fn a_failing_conversation_waits_longer_each_time_without_holding_the_others() {
        let minutes = |n: u64| Duration::from_secs(n * 60);
        let mut retry = Retries::default();
        let mut now = Duration::ZERO;
        for expected in [1, 5, 15, 60, 60] {
            assert!(!retry.waiting("a", now));
            assert_eq!(retry.postpone("a", now), minutes(expected));
            assert!(retry.waiting("a", now + minutes(expected) - Duration::from_secs(1)));
            assert!(!retry.waiting("b", now));
            now += minutes(expected);
            retry.prune(now);
        }
        // Deu certo: a próxima falha recomeça do primeiro degrau.
        retry.done("a");
        assert!(!retry.waiting("a", now));
        assert_eq!(retry.postpone("a", now), minutes(1));
        // Vaga local ocupada volta na volta seguinte e não sobe degrau: a falha depois dela espera 5 min.
        now += minutes(1);
        assert_eq!(retry.hold("a", now), TICK);
        assert!(retry.waiting("a", now) && !retry.waiting("a", now + TICK));
        now += TICK;
        assert_eq!(retry.postpone("a", now), minutes(5));
        // Conversa que deixou de ser tentada sai da lista.
        retry.prune(now + minutes(125));
        assert!(retry.0.is_empty());
    }

    #[test]
    fn memory_summary_of_a_closed_session_stops_at_the_size_it_had() {
        let dir = tempfile::tempdir().unwrap();
        let host = TestHost::new(dir.path());
        let store = Store::new(&dir.path().join("store"));
        let path = dir.path().join("claude.jsonl");
        let line = |id: &str, minute: u32, text: &str| {
            let time = format!("2026-01-01T00:{minute:02}:00Z");
            json!({"type":"user","uuid":id,"timestamp":time,"message":{"role":"user","content":text}})
                .to_string()
        };
        let row: SessionRow =
            serde_json::from_value(json!({"name":"tema","provider":"claude","jsonl":path})).unwrap();
        let before = format!("{}\n", line("a", 1, "pedido de antes"));
        let after = line("b", 2, "pedido de outra vida");
        std::fs::write(&path, format!("{before}{after}\n")).unwrap();
        let read = |until: Option<u64>| {
            let mut batch = Capture::begin(&store, "key", "tema").unwrap();
            batch.resume_skipped(dir.path(), 7).unwrap();
            read_events(dir.path(), &mut batch, &row, &host, dir.path(), 1.0, 0, until).unwrap();
            batch
        };
        let closed = read(Some(before.len() as u64));
        assert!(closed.input().contains("pedido de antes"));
        assert!(!closed.input().contains("outra vida"));
        // A posição já resumida depois do fechamento ainda é achada, e não sobra nada a resumir.
        read(None).skip(dir.path(), 7, "claude", "conversa").unwrap();
        let done = read(Some(before.len() as u64));
        assert!(!done.waiting() && !done.has_events());
        assert!(!done.ready(true).unwrap());
    }

    #[test]
    fn memory_summary_destination_hides_secrets_and_pins_the_endpoint_and_model() {
        let mut config = WriterConfig {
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
        let host = TestHost::new(dir);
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
                gather(dir, &authorized(sid, path), "life", &row, &host, dir, 1.0, 0, tail, None).unwrap();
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
        let scope = || Scope {
            provider: "claude".into(),
            name: "tema".into(),
            key: Some("life".into()),
            sid: Some("sid".into()),
            project: project::resolve(&root, &cwd).unwrap(),
            transcript: None,
            transfer: None,
            claude_terminal: false,
            public_life: "k:life".into(),
            cwd: cwd.clone(),
            life: "k:life".into(),
            generation: settings::read(dir).unwrap().generation,
        };
        remember_project(dir, "life", &cwd);
        in_scope(dir, &scope(), None, |_| Ok(())).unwrap();
        project::bind(&root, &cwd, &other).unwrap();
        remember_project(dir, "life", &cwd);
        assert!(matches!(in_scope(dir, &scope(), None, |_| Ok(())), Err(Error::UnknownProject)));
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
        let host = TestHost::new(dir.path());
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
            read_events(dir.path(), &mut batch, &row, &host, dir.path(), 1.0, 0, None).unwrap();
            assert!(batch.input().contains("pedido"), "{provider}");
        }
    }

    #[test]
    fn memory_summary_finds_the_saved_position_before_the_capture_start() {
        let dir = tempfile::tempdir().unwrap();
        let host = TestHost::new(dir.path());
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
        read_events(dir.path(), &mut first, &row, &host, dir.path(), 1.0, 0, None).unwrap();
        first.skip(dir.path(), 7, "claude", "conversa").unwrap();
        let new = line("b", "2026-01-01T00:01:00Z", "pedido novo");
        std::fs::write(&path, format!("{old}\n{new}\n")).unwrap();
        let mut batch = Capture::begin(&store, "key", "tema").unwrap();
        batch.resume_skipped(dir.path(), 7).unwrap();
        // A troca de modelo levou o início da captura para depois da posição salva.
        read_events(dir.path(), &mut batch, &row, &host, dir.path(), 1_767_225_601.0, 0, None).unwrap();
        assert!(batch.ready(true).unwrap());
        assert!(batch.input().contains("pedido novo"));
        assert!(!batch.input().contains("pedido antigo"));
    }

    /// Uma conversa do Claude com uma linha por minuto, lida como a volta da captura lê.
    struct Talk {
        dir: tempfile::TempDir,
        host: TestHost,
        row: SessionRow,
        path: std::path::PathBuf,
    }

    impl Talk {
        fn new() -> Self {
            Self::of("claude")
        }

        fn of(provider: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("conversa.jsonl");
            Self {
                host: TestHost::new(dir.path()),
                row: serde_json::from_value(json!({"name":"tema","provider":provider,"jsonl":path})).unwrap(),
                path,
                dir,
            }
        }

        fn line(id: &str, minute: u32, text: &str) -> String {
            let time = format!("2026-01-01T{:02}:{:02}:00Z", minute / 60, minute % 60);
            let line = json!({"type":"user","uuid":id,"timestamp":time,"message":{"role":"user","content":text}});
            format!("{line}\n")
        }

        /// Resultados de ferramenta: enchem o arquivo e não entram no lote.
        fn tools(from: u32, count: u32) -> String {
            (from..from + count)
                .map(|minute| {
                    let time = format!("2026-01-01T{:02}:{:02}:00Z", minute / 60, minute % 60);
                    let result = json!([{"type":"tool_result","tool_use_id":format!("t{minute}"),"content":"x".repeat(2000)}]);
                    let line = json!({"type":"user","uuid":format!("r{minute}"),"timestamp":time,"message":{"role":"user","content":result}});
                    format!("{line}\n")
                })
                .collect()
        }

        fn append(&self, text: &str) {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).unwrap();
            file.write_all(text.as_bytes()).unwrap();
        }

        /// O lote da volta e quantos bytes da conversa ela leu.
        fn read(&self) -> (Capture, u64) {
            let dir = self.dir.path();
            let store = Store::new(&dir.join("store"));
            let mut batch = Capture::begin(&store, "key", "tema").unwrap();
            batch.resume_skipped(dir, 7).unwrap();
            READ.with(|total| total.set(0));
            read_events(dir, &mut batch, &self.row, &self.host, dir, 1.0, 0, None).unwrap();
            (batch, READ.with(|total| total.get()))
        }

        /// O que um reinício do servidor perde.
        fn restart(&self) {
            progress::forget(&self.path);
        }

        fn size(&self) -> u64 {
            std::fs::metadata(&self.path).unwrap().len()
        }
    }

    #[test]
    fn a_conversation_that_only_grew_is_not_read_again() {
        let talk = Talk::new();
        talk.append(&(Talk::line("a", 0, "pedido a") + &Talk::tools(1, 300)));
        let (first, read) = talk.read();
        assert_eq!(read, talk.size());
        assert!(!first.ready(false).unwrap());
        let before = talk.size();
        talk.append(&(Talk::tools(301, 5) + &Talk::line("b", 306, "pedido b")));
        let (grown, read) = talk.read();
        // As linhas da última janela do filtro do `--resume` são relidas; as outras, não.
        assert!(read < talk.size() - before + 20_000, "leu {read} de {}", talk.size());
        talk.restart();
        let (whole, read) = talk.read();
        assert_eq!(read, talk.size());
        assert_eq!(grown.input(), whole.input(), "o lote continuado é o de quem lê tudo");
        assert!(grown.input().contains("pedido a") && grown.input().contains("pedido b"));
    }

    #[test]
    fn a_restart_reads_from_the_last_summarized_event_and_loses_nothing() {
        let talk = Talk::new();
        talk.append(&(Talk::tools(0, 300) + &Talk::line("a", 301, "pedido a")));
        let dir = talk.dir.path();
        talk.read().0.skip(dir, 7, "claude", "conversa").unwrap();
        talk.append(&Talk::line("b", 303, "pedido b"));
        let (batch, read) = talk.read();
        assert!(read < 10_000, "a posição do lote gravado foi procurada desde o começo: {read}");
        assert!(batch.input().contains("pedido b") && !batch.input().contains("pedido a"));
        // Caiu depois de ler e antes de gravar o resumo: o que foi lido volta.
        talk.restart();
        talk.append(&Talk::line("c", 305, "pedido c"));
        let (batch, read) = talk.read();
        assert!(read < 10_000, "o reinício releu {read} de {}", talk.size());
        let input = batch.input();
        assert!(input.contains("pedido b") && input.contains("pedido c") && !input.contains("pedido a"));
        // Caiu depois de gravar o resumo e antes de guardar a posição dele: vale a anterior.
        batch.skip(dir, 7, "claude", "conversa").unwrap();
        talk.restart();
        talk.append(&Talk::line("d", 307, "pedido d"));
        let (batch, read) = talk.read();
        assert!(read < 10_000);
        assert!(batch.input().contains("pedido d") && !batch.input().contains("pedido c"));
    }

    #[test]
    fn a_rewritten_conversation_discards_the_kept_position() {
        let (a, b, c) = (Talk::line("a", 301, "pedido a"), Talk::line("b", 303, "pedido b"), Talk::line("c", 305, "pedido c"));
        for restarted in [false, true] {
            let talk = Talk::new();
            talk.append(&(Talk::tools(0, 300) + &a));
            talk.read().0.skip(talk.dir.path(), 7, "claude", "conversa").unwrap();
            talk.append(&b);
            assert!(talk.read().0.input().contains("pedido b"));
            // Regravada e maior: a posição já resumida mudou de lugar.
            if restarted {
                talk.restart();
            }
            let text = Talk::line("z", 0, "outro começo") + &a + &b + &c + &Talk::tools(306, 310);
            std::fs::write(&talk.path, text).unwrap();
            let (batch, _) = talk.read();
            let input = batch.input();
            assert!(input.contains("pedido b") && input.contains("pedido c"), "reinício: {restarted}");
            assert!(!input.contains("pedido a") && !input.contains("outro começo"));
        }
    }

    #[test]
    fn a_rewritten_copy_of_the_resumed_position_stays_discarded() {
        let talk = Talk::new();
        let (a, b, c) = (Talk::line("a", 5, "pedido a"), Talk::line("b", 6, "pedido b"), Talk::line("c", 7, "pedido c"));
        talk.append(&(Talk::line("o", 0, "pedido velho") + &a));
        let dir = talk.dir.path();
        talk.read().0.skip(dir, 7, "claude", "conversa").unwrap();
        talk.append(&b);
        assert!(talk.read().0.input().contains("pedido b"));
        // O `--resume` regrava no fim o que já estava na conversa, também quando a leitura continua depois dele.
        for new in [c, Talk::line("d", 20, "pedido d"), Talk::line("e", 30, "pedido e")] {
            talk.append(&(new + &a + &b));
            let input = talk.read().0.input();
            assert_eq!((input.matches("pedido a").count(), input.matches("pedido b").count()), (0, 1));
        }
        let input = talk.read().0.input();
        assert!(["pedido c", "pedido d", "pedido e"].iter().all(|text| input.matches(text).count() == 1));
    }

    /// O aviso tardio não anda o relógio do filtro: as cópias depois dele ainda se comparam com originais de antes.
    #[test]
    fn copies_written_after_a_late_notice_stay_discarded() {
        let talk = Talk::new();
        let said: String = [("m1", 0), ("m2", 30), ("m3", 50)]
            .map(|(id, second)| Talk::line(id, 0, &format!("fala {id}")).replace(":00Z", &format!(":{second:02}Z")))
            .concat();
        let notice = json!({"type":"queue-operation","operation":"enqueue","timestamp":"2026-01-01T00:16:00Z",
            "content":"<task-notification>\n<task-id>t1</task-id>\n<status>completed</status>\n<summary>Pronto</summary>\n</task-notification>"});
        talk.append(&said);
        talk.read();
        talk.append(&format!("{notice}\n"));
        talk.read();
        for new in [Talk::line("u", 33, "fala u"), Talk::line("v", 36, "fala v")] {
            talk.append(&(said.clone() + &new));
            let input = talk.read().0.input();
            for id in ["m1", "m2", "m3", "u"] {
                assert_eq!(input.matches(&format!("fala {id}")).count(), 1, "{id}");
            }
        }
    }

    /// O Pi só entrega a pergunta ao ler a linha seguinte: o ponto de parada cai entre as duas.
    #[test]
    fn a_question_held_until_the_next_line_stays_in_the_batch() {
        let (continued, whole) = (Talk::of("pi"), Talk::of("pi"));
        let mut second = 0;
        // Resposta logo depois da pergunta e resposta que demorou mais que a janela.
        for (turn, wait) in [10, 200, 5, 90, 30].into_iter().enumerate() {
            for (role, pause) in [("user", 300), ("assistant", wait)] {
                second += pause;
                let time = format!("2026-01-01T00:{:02}:{:02}Z", second / 60, second % 60);
                let line = json!({"type":"message","id":format!("{role}{turn}"),"timestamp":time,
                    "message":{"role":role,"timestamp":(1_767_225_600_u64 + second) * 1000,"content":[{"type":"text","text":format!("fala {role} {turn}")}]}});
                continued.append(&format!("{line}\n"));
                whole.append(&format!("{line}\n"));
                whole.restart();
                let input = continued.read().0.input();
                assert_eq!(input, whole.read().0.input(), "{role} {turn}");
                assert!(input.contains(&format!("fala {role} {turn}")) && input.contains("fala user 0"));
            }
        }
    }

    #[test]
    fn a_full_batch_leaves_the_rest_of_the_conversation_for_the_next_one() {
        let talk = Talk::new();
        let long = |id: &str, minute| Talk::line(id, minute, &format!("{id} {}", "palavra ".repeat(1200)));
        talk.append(&(long("a", 0) + &long("b", 2) + &Talk::tools(4, 300) + &long("c", 306)));
        let (first, read) = talk.read();
        assert!(first.full() && read < 30_000, "leu {read} de {}", talk.size());
        first.skip(talk.dir.path(), 7, "claude", "conversa").unwrap();
        let (second, _) = talk.read();
        assert_ne!(first.input(), second.input());
        // Os dois lotes juntos são a conversa inteira, na ordem.
        let mut left = second;
        let mut ends = vec![first.last().unwrap().to_owned()];
        while left.full() {
            ends.push(left.last().unwrap().to_owned());
            left.skip(talk.dir.path(), 7, "claude", "conversa").unwrap();
            left = talk.read().0;
        }
        assert!(left.last().unwrap().starts_with("c#"), "{ends:?}");
        assert!(left.input().contains("c palavra"));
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
        assert_eq!(
            classify_api_refusal("anthropic", 400, br#"{"error":{"message":"You have reached your specified API usage limits."}}"#),
            Some(ApiRefusal::Billing)
        );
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
        // Recarregado o crédito, o resumo volta em até meia hora.
        assert_eq!(API_REFUSAL_COOLDOWN, Duration::from_secs(30 * 60));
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
