//! A rodada do servidor: uma por vez, numa tarefa própria, com o estado em disco para a tela ler e para a subida
//! retomar. Só o pedido explícito para; a página que fecha não para nada.
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use hangar_costs::pricing::{Pricing, default_dir};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::cases::{self, ReviewError, ReviewRequest, Reviews};
use crate::draft::{self, DraftUpdate, Drafts, PutError};
use crate::generate::write::{self as authoring, CaseRequest, CheckPhase, SaveError};
use crate::driver::{self, Driver, HttpDriver};
use crate::duel::{self, Refusal, request::Uploads};
use crate::estimate::{self, Estimate};
use crate::newrun::{self, EstimateRequest};
use crate::record::{self, RunLock};
use crate::report;
use crate::roster::{self, NewCompetitor, RosterError, VariantRequest};
use crate::runner::{self, CapStop, Plan, Summary, Timing};
use crate::standby::{Control, Lifted, Paused};
use crate::start::{self, Allocated, NewRun, Resumed, Selection, Setup};
use crate::suite::Category;
use crate::usage;
use crate::verdict;
use crate::view::{self, Live};

pub(crate) type Fut<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

const STATE_FILE: &str = "service.json";
/// A leitura das cotas força o servidor a perguntar aos provedores: a estimativa que muda a cada escolha reusa a
/// leitura recente.
const QUOTA_FRESH: Duration = Duration::from_secs(120);
const ACTIVE_FILE: &str = "active.json";

/// Estado de uma rodada (`state` do contrato).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Running,
    Stopping,
    Interrupted,
    Stopped,
    Done,
}

impl Phase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Interrupted => "interrupted",
            Self::Stopped => "stopped",
            Self::Done => "done",
        }
    }

    pub(crate) const fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }
}

/// Gasto de uma tentativa que não chegou ao registro (servidor caiu, Parar): entra no teto e no custo da rodada.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LostCost {
    pub exec_id: String,
    pub opened_ts: f64,
    pub usd: Option<f64>,
    /// `transcript` (lido da conversa), `estimate` (sem conversa legível, o previsto) ou `unknown`.
    pub source: String,
    /// `usd` é só a parte que se leu.
    #[serde(default)]
    pub partial: bool,
}

impl LostCost {
    pub(crate) const fn unpriced(&self) -> bool {
        self.usd.is_none() || self.partial
    }

    /// Sem o valor inteiro, conta o previsto. O que já se leu e passou do previsto segue como parte do gasto.
    fn assume(&mut self, forecast: Option<f64>) {
        if let Some(forecast) = forecast.filter(|forecast| self.usd.is_none_or(|known| known < *forecast)) {
            self.usd = Some(forecast);
            self.source = "estimate".to_owned();
            self.partial = false;
        }
    }
}

/// `runs/<id>/service.json`: o que o servidor sabe da rodada além do que ela grava.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct RunState {
    #[serde(default)]
    pub request_id: Option<String>,
    pub state: Phase,
    #[serde(default)]
    pub error: Option<String>,
    /// Retomadas da subida e quantas execuções tinham registro na última: sem nenhuma nova desde ela, a próxima queda
    /// não retoma sozinha.
    #[serde(default)]
    pub auto_resumes: u32,
    #[serde(default)]
    pub recorded_at_resume: Option<usize>,
    #[serde(default)]
    pub lost: Vec<LostCost>,
    /// Parou pelo teto: Continuar pede um teto maior.
    #[serde(default)]
    pub capped: bool,
    /// As execuções sem valor em US$ que a parada pelo teto mostrou: Continuar com um limite novo as aceita.
    #[serde(default)]
    pub offered_unpriced: BTreeSet<String>,
    /// As já aceitas; outra sem valor para a fila de novo. Vale para as novas tentativas da mesma: parar em cada uma
    /// impediria a segunda falha seguida, que pausa o agente e deixa seguir sem ele.
    #[serde(default)]
    pub accepted_unpriced: BTreeSet<String>,
    #[serde(default)]
    pub paused: Vec<Paused>,
    #[serde(default)]
    pub dropped: Vec<String>,
}

/// `Ok(None)`: a rodada não tem o arquivo. Ilegível é erro: quem grava por cima do padrão apagaria o Parar e o
/// `request_id` que estavam nele.
pub(crate) fn load_state(root: &Path, run_id: &str) -> Result<Option<RunState>, String> {
    state_in(&view::run_dir(root, run_id))
}

pub(crate) fn state_in(run_dir: &Path) -> Result<Option<RunState>, String> {
    let path = run_dir.join(STATE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    serde_json::from_str(&text).map(Some).map_err(|error| format!("{}: {error}", path.display()))
}

/// Para mostrar e contar: o ilegível aparece como a rodada que parou no meio, com o motivo.
pub(crate) fn read_state(root: &Path, run_id: &str) -> Option<RunState> {
    load_state(root, run_id).unwrap_or_else(|error| Some(RunState { error: Some(format!("o estado da rodada não se lê ({error})")), ..RunState::default() }))
}

/// Quem saiu da comparação, para o placar e a CLI; sem o estado do servidor, ninguém. O ilegível é erro: quem saiu
/// entraria no veredito.
pub(crate) fn dropped_in(run_dir: &Path) -> Result<Vec<String>, String> {
    Ok(state_in(run_dir)?.map(|state| state.dropped).unwrap_or_default())
}

fn write_state(root: &Path, run_id: &str, state: &RunState) -> Result<(), String> {
    let path = view::run_dir(root, run_id).join(STATE_FILE);
    let bytes = serde_json::to_vec_pretty(state).map_err(|error| error.to_string())?;
    hangar_core::fs::atomic_write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))
}

fn read_active(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(ACTIVE_FILE)).ok()?;
    serde_json::from_str::<Value>(&text).ok()?["run_id"].as_str().map(str::to_owned)
}

fn write_active(root: &Path, run_id: &str) -> Result<(), String> {
    let path = root.join(ACTIVE_FILE);
    std::fs::create_dir_all(root).map_err(|error| format!("{}: {error}", root.display()))?;
    hangar_core::fs::atomic_write(&path, json!({"run_id": run_id}).to_string().as_bytes()).map_err(|error| format!("{}: {error}", path.display()))
}

fn clear_active(root: &Path) {
    let path = root.join(ACTIVE_FILE);
    if let Err(error) = std::fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("hangar-server bench: {}: {error}", path.display());
    }
}

/// Execuções planejadas com registro.
fn recorded_count(root: &Path, run_id: &str) -> usize {
    let Ok(run) = view::read_run(root, run_id) else { return 0 };
    let events = view::read_exec_events(&view::run_dir(root, run_id).join("events.jsonl"));
    view::planned(&run).iter().filter(|exec| events.get(&exec.id).is_some_and(|events| events.recorded)).count()
}

/// O competidor de cada execução que ainda falta; as de quem saiu da comparação não faltam. Sem o `run.json` não se sabe,
/// e nenhuma fecharia a rodada como pronta.
fn missing(root: &Path, run_id: &str, dropped: &[String]) -> Result<Vec<String>, String> {
    let run = view::read_run(root, run_id)?;
    let events = view::read_exec_events(&view::run_dir(root, run_id).join("events.jsonl"));
    Ok(view::planned(&run).into_iter().filter(|exec| !dropped.contains(&exec.competitor) && !events.get(&exec.id).is_some_and(|events| events.recorded)).map(|exec| exec.competitor).collect())
}

/// O motivo da pausa de quem tem uma página que o disco recusou.
const UNSAVED_PAGE: &str = "a página dele ainda não foi guardada no disco";

/// Quem tem página só na cópia: a sessão já fechou e a gravação falhou. A de sessão ainda aberta não conta, porque
/// Continuar não a fecharia.
fn unsaved_pages(root: &Path, run_id: &str, dropped: &[String]) -> Result<BTreeSet<String>, String> {
    let run = view::read_run(root, run_id)?;
    if !record::is_duel(&run) {
        return Ok(BTreeSet::new());
    }
    let dir = view::run_dir(root, run_id);
    let events = record::read_events(&dir.join("events.jsonl")).map_err(|error| format!("events.jsonl: {error}"))?;
    let waits = |id: &str| events.recorded.contains(id) && !events.unclosed.contains_key(id) && crate::duel::page::waits(&dir.join("exec").join(id));
    Ok(view::planned(&run).into_iter().filter(|exec| !dropped.contains(&exec.competitor) && waits(&exec.id)).map(|exec| exec.competitor).collect())
}

/// Apaga a cópia guardada de quem saiu: a rodada terminou, e nada mais a recolheria. A de sessão ainda aberta fica.
fn forget_copies(root: &Path, run_id: &str, dropped: &[String]) -> Result<(), String> {
    let run = view::read_run(root, run_id)?;
    if dropped.is_empty() || !record::is_duel(&run) {
        return Ok(());
    }
    let paths = record::paths_of(root, run_id, &run)?;
    let events = record::read_events(&paths.events_file()).map_err(|error| format!("events.jsonl: {error}"))?;
    for exec in view::planned(&run).iter().filter(|exec| dropped.contains(&exec.competitor) && !events.unclosed.contains_key(&exec.id)) {
        crate::copy::remove_entry(&paths.work_dir(&exec.id)).map_err(|error| error.to_string())?;
    }
    runner::remove_if_empty(&paths.run_work_dir());
    Ok(())
}

/// Por que a rodada ainda não terminou; nulo quando não falta nada.
fn left_to_do(root: &Path, run_id: &str, paused: &[Paused], dropped: &[String]) -> Result<Option<String>, String> {
    let missing = missing(root, run_id, dropped)?.len();
    if missing == 0 && unsaved_pages(root, run_id, dropped)?.is_empty() {
        return Ok(None);
    }
    if missing == 0 && paused.is_empty() {
        return Ok(Some("há página que ainda não foi guardada no disco; Continuar tenta de novo".to_owned()));
    }
    Ok(Some(unfinished_reason(root, run_id, paused, missing)))
}

/// O nome do competidor no `run.json`; sem ele, o id.
fn competitor_name(run: &Value, id: &str) -> String {
    let found = run["competitors"].as_array().into_iter().flatten().find(|competitor| competitor["id"] == id);
    found.and_then(|competitor| competitor["name"].as_str()).unwrap_or(id).to_owned()
}

/// As sessões que não fecharam, para o motivo da rodada; nulo sem nenhuma. O nome da sessão diz também o pedido: no duelo
/// vai o do agente, senão o motivo contaria de quem é a página que falta.
fn unclosed_text(root: &Path, run_id: &str, sessions: &[String]) -> Option<String> {
    if sessions.is_empty() {
        return None;
    }
    let run = view::read_run(root, run_id).unwrap_or_default();
    let planned = if record::is_duel(&run) { view::planned(&run) } else { Vec::new() };
    let shown = sessions.iter().map(|session| {
        // O servidor pode abrir com um final a mais no nome pedido; o nome de um agente pode ser o começo do de outro.
        let exec = planned.iter().filter(|exec| session.starts_with(&exec.session)).max_by_key(|exec| exec.session.len());
        exec.map_or_else(|| session.clone(), |exec| competitor_name(&run, &exec.competitor))
    });
    Some(format!("sessões que não fecharam: {}", shown.collect::<Vec<_>>().join(", ")))
}

/// Por que a rodada parou com execução faltando: quem não iniciou ou bateu no limite, pelo nome, ou o que ficou sem registro.
fn unfinished_reason(root: &Path, run_id: &str, paused: &[Paused], missing: usize) -> String {
    let run = view::read_run(root, run_id).unwrap_or_default();
    let who: Vec<String> = paused
        .iter()
        .map(|paused| {
            let name = competitor_name(&run, &paused.competitor);
            if paused.started { format!("{name} parou: {}", paused.reason) } else { format!("{name} não conseguiu iniciar ({})", paused.reason) }
        })
        .collect();
    if who.is_empty() {
        format!("{missing} execução(ões) ficaram sem registro; Continuar refaz só elas")
    } else {
        format!("{}; tente de novo ou siga sem ele", who.join("; "))
    }
}

/// O que a rodada precisa do servidor, sem o tipo do driver: a tarefa roda com o HTTP, o de demonstração ou o dos testes.
/// Antes de abrir cada execução: com um motivo, a fila para.
pub(crate) type Cap = Box<dyn FnMut() -> Fut<Option<CapStop>> + Send>;

/// O [`cap_reached`] de cada pergunta, lido fora do laço do servidor. `extra`: tentativas cortadas que o
/// `service.json` ainda não tem (a retomada pelo terminal não o grava).
pub(crate) fn cap_of(plan: Arc<Plan>, pricing: Arc<Pricing>, extra: Vec<LostCost>) -> Cap {
    let extra = Arc::new(extra);
    Box::new(move || {
        let (plan, pricing, extra) = (plan.clone(), pricing.clone(), extra.clone());
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let paths = &plan.paths;
                let known = std::cell::LazyCell::new(|| (runner::plan_execs(&plan), estimate::load_history(&paths.root, Some(&paths.run_id))));
                cap_reached(&paths.root, &paths.run_id, &pricing, &extra, |exec_id| {
                    let (execs, history) = &*known;
                    estimated(&plan, execs.iter().find(|exec| exec.id == exec_id)?, history)
                })
            })
            .await
            .unwrap_or_else(|error| Some(unread_spend(&error.to_string())))
        })
    })
}

pub(crate) trait Launch: Send + Sync + 'static {
    fn run(&self, plan: Arc<Plan>, skip: BTreeSet<String>, cancel: Fut<()>, cap: Cap, control: Arc<Control>) -> Fut<std::io::Result<Summary>>;
    fn resume(&self, setup: Setup, run_id: String) -> Fut<Result<Resumed, String>>;
    fn quotas(&self) -> Fut<Result<Value, String>>;
    /// Fecha pelo nome as sessões que sobraram, sem suíte nem clone; volta as que não fecharam.
    fn close_orphans(&self, root: PathBuf, run_id: String) -> Fut<Result<Vec<String>, String>>;
}

struct Launcher<D>(Arc<D>);

impl<D: Driver> Launch for Launcher<D> {
    fn run(&self, plan: Arc<Plan>, skip: BTreeSet<String>, cancel: Fut<()>, cap: Cap, control: Arc<Control>) -> Fut<std::io::Result<Summary>> {
        let driver = self.0.clone();
        Box::pin(async move { runner::run_capped(driver, plan, &skip, cancel, cap, &control).await })
    }

    fn resume(&self, setup: Setup, run_id: String) -> Fut<Result<Resumed, String>> {
        let driver = self.0.clone();
        Box::pin(async move { start::resume(driver.as_ref(), &setup, &run_id, &[], None).await })
    }

    fn quotas(&self) -> Fut<Result<Value, String>> {
        let driver = self.0.clone();
        Box::pin(async move { driver.quotas().await.map_err(|error| error.to_string()) })
    }

    fn close_orphans(&self, root: PathBuf, run_id: String) -> Fut<Result<Vec<String>, String>> {
        let driver = self.0.clone();
        Box::pin(async move { start::close_orphans(driver.as_ref(), &root, &run_id).await })
    }
}

/// O fim de uma rodada, para o aviso ao dono.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub run_id: String,
    pub state: Phase,
    /// O placar de quem terminou; o aviso monta a frase no idioma de quem recebe.
    pub headline: Option<verdict::Headline>,
    /// Por que parou, no texto do servidor.
    pub error: Option<String>,
    /// `duel` no duelo de layout, `request` no pedido livre; nulo na rodada de testes.
    pub kind: Option<&'static str>,
    /// Conta os fins deste servidor: a mesma rodada interrompida duas vezes com o mesmo motivo ainda são dois avisos.
    pub serial: u64,
}

/// O evento `bench` da lista: `{active, finished, available}` e, depois da primeira gravação numa votação,
/// `duel: {run_id, revision}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Feed {
    pub event: Value,
    pub finished: Option<Finished>,
    /// O último duelo com votação gravada e a revisão dela.
    pub duel: Option<(String, u64)>,
}

impl Feed {
    /// Monta o evento de novo; `false` quando ele não muda.
    fn compose(&mut self, active: Value, available: bool) -> bool {
        let mut event = json!({
            "active": active,
            "finished": self.finished.as_ref().map(|finished| {
                let mut end = json!({"run_id": finished.run_id, "state": finished.state});
                if let Some(kind) = finished.kind {
                    end["kind"] = kind.into();
                }
                end
            }),
            "available": available,
        });
        if let Some((run_id, revision)) = &self.duel {
            event["duel"] = json!({"run_id": run_id, "revision": revision});
        }
        let changed = self.event != event;
        self.event = event;
        changed
    }
}

/// Corpo do `POST /api/bench/runs`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRequest {
    pub suite: PathBuf,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub cases: Vec<String>,
    pub competitors: Vec<String>,
    pub env: String,
    #[serde(default = "one")]
    pub repeat: u32,
    #[serde(default)]
    pub parallel: Option<usize>,
    #[serde(default)]
    pub max_usd: Option<f64>,
    pub request_id: String,
    /// Clone de cada repositório da suíte; o que faltar vem da rodada mais nova da mesma suíte cuja pasta ainda serve.
    #[serde(default)]
    pub repos: BTreeMap<String, PathBuf>,
    #[serde(default)]
    pub competitors_file: Option<PathBuf>,
    #[serde(default)]
    pub allow_unestimated: bool,
    /// Um terço dos casos vira a prova final escondida.
    #[serde(default)]
    pub holdout: bool,
}

const fn one() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    /// O servidor ainda não ligou o driver.
    Unavailable,
    Invalid(String),
    /// Repositório dos casos sem pasta que sirva: quem pede diz onde ela está.
    CloneMissing(String),
    /// A estimativa passa do teto pedido.
    Refused(String),
    Active { run_id: String },
    NotFound,
    /// Parar uma rodada que não está rodando.
    NotActive,
    /// Continuar uma rodada que já tem tudo registrado.
    Finished,
    /// O rascunho mudou noutro aparelho: o de agora vai junto.
    Conflict(Value),
    TooLarge,
    /// Execução da prova final escondida: só a nota total aparece.
    Hidden,
    /// Já há uma conferência de caso rodando neste servidor.
    CheckActive { check_id: String },
    /// O caso já existe na suíte.
    CaseExists(String),
    /// Gravar um caso sem a conferência ter passado.
    NotChecked(String),
    /// Suíte, caso ou teste que não existe, com o motivo.
    Missing(String),
    /// Tirar o teste deixaria o caso sem nota.
    LastTest,
    /// Tirar um teste enquanto a última rodada da suíte ainda pode dar nota com ele.
    RunUnfinished { run_id: String },
    /// Novo competidor com o nome ou a combinação de outro.
    CompetitorExists(String),
    /// Tirar um competidor que já entrou numa rodada.
    CompetitorRan,
    /// Tentar de novo ou seguir sem um competidor que não está pausado.
    NotPaused,
    /// O `request_id` já começou uma rodada do outro tipo: devolver o id dela abriria a tela errada.
    RequestTaken { run_id: String },
    /// Um lado do duelo antes dos votos: a sessão, o custo e o tempo diriam de quem é a página.
    DuelBlind,
    /// A votação recusou; `duel` é como ela está, ou nulo sem cédula.
    Duel { refusal: Refusal, duel: Value },
    /// Este servidor não tem navegador para desenhar a página.
    NoImage,
    /// O desenho falhou agora; tentar de novo pode dar certo.
    ImageFailed(String),
    Io(String),
}

impl From<start::Refusal> for ServiceError {
    fn from(refusal: start::Refusal) -> Self {
        match refusal {
            start::Refusal::Clone(message) => Self::CloneMissing(message),
            start::Refusal::Other(message) => Self::Invalid(message),
        }
    }
}

impl From<RosterError> for ServiceError {
    fn from(error: RosterError) -> Self {
        match error {
            RosterError::Invalid(message) => Self::Invalid(message),
            RosterError::Exists(message) => Self::CompetitorExists(message),
            RosterError::Ran => Self::CompetitorRan,
            RosterError::Missing(message) => Self::Missing(message),
            RosterError::Io(message) => Self::Io(message),
        }
    }
}

impl From<ReviewError> for ServiceError {
    fn from(error: ReviewError) -> Self {
        match error {
            ReviewError::Missing(message) => Self::Missing(message),
            ReviewError::LastTest => Self::LastTest,
            ReviewError::Io(message) => Self::Io(message),
        }
    }
}

/// Solta a vaga da conferência quando a tarefa termina, até se ela cair.
struct CheckSlot(Arc<Service>);

impl Drop for CheckSlot {
    fn drop(&mut self) {
        *locked(&self.0.checking) = None;
    }
}

struct Active {
    run_id: String,
    cancel: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
    control: Arc<Control>,
    /// Fecha quando a tarefa da rodada termina.
    ended: watch::Receiver<()>,
}

enum Kind {
    New { allocated: Allocated, selection: Selection, run: NewRun },
    Resume,
    /// A queda pegou a rodada parando: só fecha as sobras.
    Cleanup,
}

pub struct Service {
    pub(crate) root: PathBuf,
    work_root: Option<PathBuf>,
    timing: Timing,
    probe: bool,
    pricing_dir: Option<PathBuf>,
    pricing: OnceLock<Arc<Pricing>>,
    progress_every: Duration,
    launcher: OnceLock<Arc<dyn Launch>>,
    /// Os arquivos que a pessoa envia ao servidor; sem ligação, o pedido livre não os aceita.
    uploads: OnceLock<Uploads>,
    /// Começar, continuar, parar, fechar e a subida decidem um de cada vez.
    gate: tokio::sync::Mutex<()>,
    active: Mutex<Option<Active>>,
    booted: AtomicBool,
    ends: AtomicU64,
    feed: watch::Sender<Feed>,
    drafts: Drafts,
    quotas: Mutex<Option<(std::time::Instant, Value)>>,
    reviews: Reviews,
    /// A conferência de caso que roda numa tarefa deste servidor.
    checking: Mutex<Option<String>>,
    /// A última conferência que terminou aqui.
    check_ended: watch::Sender<Option<String>>,
    /// Novo e tirar competidor mexem no mesmo arquivo: um de cada vez. Guarda os que a tela pediu
    /// ([`roster::Asked`]).
    roster: Mutex<roster::Asked>,
    /// Votos de todos os duelos, um pedido de cada vez.
    pub(crate) votes: Mutex<()>,
    /// Um print de página de duelo por vez.
    pub(crate) shots: tokio::sync::Mutex<()>,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn check_request_id(id: &str) -> Result<(), ServiceError> {
    if id.trim().is_empty() || id.len() > 200 {
        return Err(ServiceError::Invalid("request_id vazio ou longo demais".to_owned()));
    }
    Ok(())
}

/// Ritmo da demonstração: sessões de segundos, sem o `settle` de dez segundos do agente real.
pub(crate) const DEMO_TIMING: Timing = Timing {
    poll: Duration::from_secs(1),
    settle: Duration::from_secs(2),
    read_delay: Duration::ZERO,
    missing_polls: 3,
    problem_grace: Duration::from_secs(10),
    open_linger: Duration::from_secs(3),
};

impl Service {
    /// O serviço sobre `root` (`~/.hangar/bench`), sem driver: começar devolve indisponível até o servidor ligar um.
    #[must_use]
    pub fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self::build(root, None, Timing::REAL, true, None, Duration::from_secs(3)))
    }

    pub(crate) fn build(root: PathBuf, work_root: Option<PathBuf>, timing: Timing, probe: bool, pricing_dir: Option<PathBuf>, progress_every: Duration) -> Self {
        let service = Self {
            drafts: Drafts::new(&root),
            quotas: Mutex::new(None),
            reviews: Reviews::new(&root),
            checking: Mutex::new(None),
            check_ended: watch::channel(None).0,
            roster: Mutex::default(),
            votes: Mutex::new(()),
            shots: tokio::sync::Mutex::new(()),
            root,
            work_root,
            timing,
            probe,
            pricing_dir,
            pricing: OnceLock::new(),
            progress_every,
            launcher: OnceLock::new(),
            uploads: OnceLock::new(),
            gate: tokio::sync::Mutex::new(()),
            active: Mutex::new(None),
            booted: AtomicBool::new(false),
            ends: AtomicU64::new(0),
            feed: watch::channel(Feed { event: json!({"active": null, "finished": null, "available": false}), finished: None, duel: None }).0,
        };
        service.note_available();
        service
    }

    /// As sessões abrem no próprio servidor, pelo endereço e senha do dono.
    ///
    /// # Errors
    ///
    /// Endereço inválido.
    pub fn bind_http(&self, base: &str, token: String) -> Result<(), String> {
        self.bind(Arc::new(HttpDriver::new(base, token)?));
        Ok(())
    }

    /// Liga os arquivos enviados ao servidor, que o pedido livre leva para a cópia.
    pub fn bind_uploads(&self, open: Uploads) {
        // Só a primeira ligação vale, como a do driver.
        let _ = self.uploads.set(open);
    }

    pub(crate) fn upload(&self, name: &str) -> Result<std::io::Result<std::fs::File>, ServiceError> {
        self.uploads.get().map(|open| open(name)).ok_or(ServiceError::Unavailable)
    }

    /// Sessões simuladas sobre a suíte de `hangar-server bench demo-suite`, sem abrir agente nenhum.
    #[must_use]
    pub fn demo(root: PathBuf) -> Arc<Self> {
        // Nenhum agente roda nas cópias: elas podem ficar sob a pasta da bancada.
        let work = root.join("work");
        let service = Self::build(root, Some(work), DEMO_TIMING, false, None, Duration::from_secs(1));
        service.bind(Arc::new(crate::demo::DemoDriver::new(service.root.join("demo-transcripts"))));
        Arc::new(service)
    }

    pub(crate) fn bind<D: Driver>(&self, driver: Arc<D>) {
        let _ = self.launcher.set(Arc::new(Launcher(driver)));
    }

    /// Quem já usa a bancada: alguma rodada, o arquivo de competidores ou o rascunho com uma suíte. Só olha o disco,
    /// sem montar placar; a página, a busca, a dica e a novidade da bancada seguem este campo.
    #[must_use]
    pub fn available(&self) -> bool {
        view::has_run(&self.root) || newrun::competitors_file(&self.root, None).is_file() || self.drafts.names_suite()
    }

    /// Republica o `available` do evento quando ele muda: o rascunho e os competidores mudam fora de uma rodada, e a
    /// rodada pelo terminal e o arquivo editado à mão mudam fora do servidor.
    pub fn note_available(&self) -> bool {
        let available = self.available();
        self.feed.send_if_modified(|feed| {
            if feed.event["available"] == available {
                return false;
            }
            let active = feed.event["active"].clone();
            feed.compose(active, available)
        });
        available
    }

    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Feed> {
        self.feed.subscribe()
    }

    pub(crate) fn pricing(&self) -> Arc<Pricing> {
        self.pricing.get_or_init(|| Arc::new(Pricing::load(&self.pricing_dir.clone().unwrap_or_else(default_dir)))).clone()
    }

    fn setup(&self) -> Setup {
        Setup { root: self.root.clone(), timing: self.timing, pricing: self.pricing(), probe: self.probe }
    }

    fn active_id(&self) -> Option<String> {
        locked(&self.active).as_ref().map(|active| active.run_id.clone())
    }

    pub(crate) fn live(&self, run_id: &str) -> Live {
        Live { running_here: self.active_id().as_deref() == Some(run_id), booted: self.booted.load(Ordering::Acquire) }
    }

    /// O resumo como a tela o vê; os registros são lidos fora do laço do servidor.
    async fn summary(&self, run_id: String) -> Option<view::RunSummary> {
        let (root, live, pricing) = (self.root.clone(), self.live(&run_id), self.pricing());
        tokio::task::spawn_blocking(move || {
            let saved = read_state(&root, &run_id);
            view::load(&root, &run_id, saved.as_ref(), live, &pricing).ok().map(|loaded| loaded.summary)
        })
        .await
        .ok()
        .flatten()
    }

    /// A votação de um duelo mudou: o outro aparelho relê a partir da revisão.
    pub(crate) fn note_duel(&self, run_id: &str, revision: u64) {
        self.feed.send_modify(|feed| {
            feed.duel = Some((run_id.to_owned(), revision));
            let (active, available) = (feed.event["active"].clone(), feed.event["available"] == true);
            feed.compose(active, available);
        });
    }

    /// Publica o andamento; `finished` troca o último fim avisado.
    async fn publish(&self, finished: Option<Finished>) {
        let active = match self.active_id() {
            Some(id) => self.summary(id).await,
            None => None,
        };
        let available = self.available();
        self.feed.send_if_modified(|feed| {
            let changed_finish = finished.is_some();
            if let Some(finished) = finished {
                feed.finished = Some(finished);
            }
            feed.compose(json!(active), available) || changed_finish
        });
    }

    fn find_request(&self, request_id: &str) -> Option<String> {
        view::run_ids(&self.root).into_iter().find(|run_id| read_state(&self.root, run_id).is_some_and(|state| state.request_id.as_deref() == Some(request_id)))
    }

    fn new_run(&self, request: StartRequest) -> Result<NewRun, ServiceError> {
        let invalid = |text: &str| ServiceError::Invalid(text.to_owned());
        check_request_id(&request.request_id)?;
        let env = driver::parse_env(&request.env).ok_or_else(|| invalid("env: use clean, user ou user_no_memory"))?;
        let category = match request.category.as_deref() {
            None | Some("" | "all") => None,
            Some(text) => Some(Category::parse(text).ok_or_else(|| invalid("category: use back ou front"))?),
        };
        if request.repeat == 0 || request.repeat > 20 {
            return Err(invalid("repeat: de 1 a 20"));
        }
        if request.parallel == Some(0) {
            return Err(invalid("parallel: maior que 0"));
        }
        if request.max_usd.is_some_and(|max| !max.is_finite() || max < 0.0) {
            return Err(invalid("max_usd: um valor em dólares"));
        }
        if request.competitors.is_empty() {
            return Err(invalid("escolha ao menos um competidor"));
        }
        Ok(NewRun {
            suite: request.suite,
            cases: request.cases,
            category,
            competitors: request.competitors,
            competitors_file: request.competitors_file,
            env,
            repos: request.repos.into_iter().collect(),
            parallel: request.parallel.unwrap_or(1),
            repeat: request.repeat,
            max_usd: request.max_usd,
            allow_unestimated: request.allow_unestimated,
            keep_copies: false,
            holdout: request.holdout,
        })
    }

    /// Começa a rodada e volta já, com o id; ela roda numa tarefa do servidor. O mesmo `request_id` devolve a mesma
    /// rodada; com outra rodando, `Active`.
    ///
    /// # Errors
    ///
    /// Ver [`ServiceError`].
    pub async fn start(self: &Arc<Self>, request: StartRequest) -> Result<String, ServiceError> {
        // Numa tarefa solta: o cliente que cai no meio largaria a reserva gravada sem a tarefa da rodada.
        let me = self.clone();
        tokio::spawn(async move { me.start_inner(request).await }).await.map_err(|error| ServiceError::Io(error.to_string()))?
    }

    async fn start_inner(self: Arc<Self>, request: StartRequest) -> Result<String, ServiceError> {
        let request_id = request.request_id.clone();
        self.reserve(request_id, None, move |me| {
            let run = me.new_run(request)?;
            let selection = start::select(&me.root, &run)?;
            if run.holdout && selection.cases.len() < crate::holdout::MIN_CASES {
                return Err(ServiceError::Invalid(format!("a prova final escondida precisa de ao menos {} casos", crate::holdout::MIN_CASES)));
            }
            let estimate = start::estimate_of(&me.root, &selection, run.repeat, &me.pricing());
            if let Some(reason) = estimate::refusal(&estimate, run.max_usd, run.allow_unestimated) {
                return Err(ServiceError::Refused(reason));
            }
            Ok((run, selection, estimate))
        })
        .await
    }

    /// Reserva a rodada que `select` monta e a põe para andar. `select` lê o disco: roda fora do laço do servidor, e só
    /// quando nenhuma outra anda.
    pub(crate) async fn reserve<F>(self: Arc<Self>, request_id: String, kind: Option<&'static str>, select: F) -> Result<String, ServiceError>
    where
        F: FnOnce(&Self) -> Result<(NewRun, Selection, Estimate), ServiceError> + Send + 'static,
    {
        if self.launcher.get().is_none() {
            return Err(ServiceError::Unavailable);
        }
        let _gate = self.gate.lock().await;
        if let Some(run_id) = self.find_request(&request_id) {
            if view::read_run(&self.root, &run_id).is_ok_and(|run| record::kind_of(&run) != kind) {
                return Err(ServiceError::RequestTaken { run_id });
            }
            self.rotate_draft(&request_id);
            return Ok(run_id);
        }
        if let Some(run_id) = self.active_id().or_else(|| read_active(&self.root)) {
            return Err(ServiceError::Active { run_id });
        }
        let me = self.clone();
        let reserved = tokio::task::spawn_blocking(move || {
            let (run, mut selection, estimate) = select(&me)?;
            let work_root = me.work_root.clone().map_or_else(|| record::work_root(&me.root), Ok).map_err(ServiceError::Io)?;
            let allocated = start::allocate(&me.root, &work_root, &run, &mut selection, &estimate).map_err(ServiceError::Io)?;
            let run_id = allocated.paths.run_id.clone();
            let marked = write_state(&me.root, &run_id, &RunState { request_id: Some(request_id.clone()), ..RunState::default() })
                .and_then(|()| write_active(&me.root, &run_id));
            if let Err(error) = marked {
                // A pasta sem a marca inteira voltaria ao mesmo request_id como uma rodada interrompida que nunca rodou.
                let dir = allocated.paths.run_dir();
                drop(allocated);
                if let Err(removed) = std::fs::remove_dir_all(&dir) {
                    eprintln!("hangar-server bench: {}: {removed}", dir.display());
                }
                return Err(ServiceError::Io(error));
            }
            me.rotate_draft(&request_id);
            Ok((allocated, selection, run))
        })
        .await
        .map_err(|error| ServiceError::Io(error.to_string()))??;
        let run_id = reserved.0.paths.run_id.clone();
        let (allocated, selection, run) = reserved;
        self.launch(run_id.clone(), Kind::New { allocated, selection, run });
        self.publish(None).await;
        Ok(run_id)
    }

    /// Pede para a rodada ativa parar: as execuções caem, as sessões vivas fecham e ela fica `stopped`.
    ///
    /// # Errors
    ///
    /// Rodada desconhecida ou que não está rodando.
    pub async fn stop(self: &Arc<Self>, run_id: &str) -> Result<(), ServiceError> {
        let _gate = self.gate.lock().await;
        let saved = load_state(&self.root, run_id);
        {
            let slot = locked(&self.active);
            match slot.as_ref() {
                Some(active) if active.run_id == run_id => {
                    let _ = active.cancel.send(true);
                }
                // Antes da subida não há tarefa: o Parar fica gravado, e a subida só fecha as sobras.
                _ if !self.booted.load(Ordering::Acquire) && read_active(&self.root).as_deref() == Some(run_id) => {}
                _ if view::safe_id(run_id) && view::run_dir(&self.root, run_id).join("run.json").is_file() => return Err(ServiceError::NotActive),
                _ => return Err(ServiceError::NotFound),
            }
        }
        // A tarefa viva já recebeu o Parar; o estado ilegível só não é regravado por cima.
        let mut state = saved.map_err(|error| ServiceError::Io(format!("{error}; o Parar não gravou")))?.unwrap_or_default();
        state.state = Phase::Stopping;
        write_state(&self.root, run_id, &state).map_err(ServiceError::Io)?;
        self.publish(None).await;
        Ok(())
    }

    /// Continua a rodada parada ou interrompida pelo caminho do `--resume`: refaz só o que não tem registro.
    /// `max_usd` troca o teto da rodada antes de continuar.
    ///
    /// # Errors
    ///
    /// Rodada desconhecida, outra rodando, rodada já terminada ou teto inválido.
    pub async fn resume(self: &Arc<Self>, run_id: &str, max_usd: Option<f64>) -> Result<(), ServiceError> {
        if self.launcher.get().is_none() {
            return Err(ServiceError::Unavailable);
        }
        if max_usd.is_some_and(|max| !max.is_finite() || max < 0.0) {
            return Err(ServiceError::Invalid("max_usd: um valor em dólares".to_owned()));
        }
        if !view::safe_id(run_id) || !view::run_dir(&self.root, run_id).join("run.json").is_file() {
            return Err(ServiceError::NotFound);
        }
        let _gate = self.gate.lock().await;
        if let Some(active) = self.active_id().or_else(|| read_active(&self.root)) {
            return if active == run_id { Ok(()) } else { Err(ServiceError::Active { run_id: active }) };
        }
        // O `hangar-server bench run` do terminal segura a rodada: continuar aqui só a marcaria interrompida.
        if view::foreign_lock(&view::run_dir(&self.root, run_id)) {
            return Err(ServiceError::Active { run_id: run_id.to_owned() });
        }
        let saved = load_state(&self.root, run_id).map_err(ServiceError::Io)?;
        let run = view::read_run(&self.root, run_id).map_err(ServiceError::Io)?;
        let finished = match &saved {
            Some(saved) => saved.state == Phase::Done,
            None => recorded_count(&self.root, run_id) == view::planned(&run).len(),
        };
        if finished {
            return Err(ServiceError::Finished);
        }
        if let Some(max) = max_usd {
            set_max_usd(&self.root, run_id, max).map_err(ServiceError::Io)?;
        }
        let mut state = saved.unwrap_or_default();
        // Continuar tenta todos de novo; o pausado que ainda não inicia volta a pausar.
        state.paused.clear();
        if max_usd.is_some() {
            state.accepted_unpriced.append(&mut state.offered_unpriced);
        }
        self.relaunch(run_id, state).await
    }

    /// Volta a rodada parada para a fila, com quem `state` deixa pausado ou fora. Quem chama segura a trava.
    async fn relaunch(self: &Arc<Self>, run_id: &str, mut state: RunState) -> Result<(), ServiceError> {
        state.state = Phase::Running;
        state.error = None;
        state.capped = false;
        state.offered_unpriced.clear();
        state.auto_resumes = 0;
        state.recorded_at_resume = None;
        let before = load_state(&self.root, run_id).map_err(ServiceError::Io)?;
        write_state(&self.root, run_id, &state).map_err(ServiceError::Io)?;
        if let Err(error) = write_active(&self.root, run_id) {
            // Nada andou: a pausa volta, para o mesmo pedido valer de novo.
            if let Some(before) = before
                && let Err(undo) = write_state(&self.root, run_id, &before)
            {
                eprintln!("hangar-server bench: {undo}");
            }
            return Err(ServiceError::Io(error));
        }
        self.launch(run_id.to_owned(), Kind::Resume);
        self.publish(None).await;
        Ok(())
    }

    /// O competidor que não conseguiu iniciar volta para a fila; a rodada parada só por causa dele continua.
    ///
    /// # Errors
    ///
    /// Rodada desconhecida, competidor que não está pausado ou, com esta parada, outra rodada rodando.
    pub async fn retry_competitor(self: &Arc<Self>, run_id: &str, competitor: &str) -> Result<(), ServiceError> {
        self.lift(run_id, competitor, false).await
    }

    /// Segue sem o competidor que não conseguiu iniciar: o que ele não fez sai da rodada, e a que só esperava por ele
    /// termina.
    ///
    /// # Errors
    ///
    /// Os mesmos do [`Self::retry_competitor`].
    pub async fn drop_competitor(self: &Arc<Self>, run_id: &str, competitor: &str) -> Result<(), ServiceError> {
        self.lift(run_id, competitor, true).await
    }

    async fn lift(self: &Arc<Self>, run_id: &str, competitor: &str, drop_out: bool) -> Result<(), ServiceError> {
        if !view::safe_id(run_id) || !view::run_dir(&self.root, run_id).join("run.json").is_file() {
            return Err(ServiceError::NotFound);
        }
        let mut waited = false;
        loop {
            let gate = self.gate.lock().await;
            let running = locked(&self.active).as_ref().filter(|active| active.run_id == run_id).map(|active| (active.control.clone(), active.ended.clone()));
            let Some((control, mut ended)) = running else { return self.lift_idle(run_id, competitor, drop_out).await };
            match if drop_out { control.drop_out(competitor) } else { control.retry(competitor) } {
                Lifted::Done => {
                    // A fila já mudou: um erro aqui diria que o pedido não valeu. O fim da rodada grava o quadro de novo.
                    if let Err(error) = self.save_board(run_id, &control) {
                        eprintln!("hangar-server bench: {run_id}: o pedido sobre {competitor} valeu e não gravou: {error}");
                    }
                    // Com a trava: o fim da rodada publica depois, e este retrato não passa por cima do dele.
                    self.publish(None).await;
                    return Ok(());
                }
                Lifted::NotPaused => return Err(ServiceError::NotPaused),
                Lifted::Closed if waited => return Err(ServiceError::Io("a rodada não terminou de fechar; tente de novo".to_owned())),
                // A passada acabou e ainda está gravando o fim: o pedido vale sobre a rodada já parada.
                Lifted::Closed => {
                    drop(gate);
                    while ended.changed().await.is_ok() {}
                    waited = true;
                }
            }
        }
    }

    /// O pedido sobre a rodada sem tarefa. Quem chama segura a trava.
    async fn lift_idle(self: &Arc<Self>, run_id: &str, competitor: &str, drop_out: bool) -> Result<(), ServiceError> {
        let mut state = load_state(&self.root, run_id).map_err(ServiceError::Io)?.unwrap_or_default();
        let Some(at) = state.paused.iter().position(|paused| paused.competitor == competitor) else { return Err(ServiceError::NotPaused) };
        if view::foreign_lock(&view::run_dir(&self.root, run_id)) {
            return Err(ServiceError::Active { run_id: run_id.to_owned() });
        }
        state.paused.remove(at);
        let save = |state: &RunState| write_state(&self.root, run_id, state).map_err(ServiceError::Io);
        let marked = self.active_id().or_else(|| read_active(&self.root));
        // Antes da subida: fica gravado, e a retomada dela já parte daqui.
        let boots = marked.as_deref() == Some(run_id);
        if drop_out {
            state.dropped.push(competitor.to_owned());
            if boots {
                return save(&state);
            }
            let left = left_to_do(&self.root, run_id, &state.paused, &state.dropped).map_err(ServiceError::Io)?;
            let Some(reason) = left else {
                (state.state, state.error, state.capped) = (Phase::Done, None, false);
                save(&state)?;
                self.clear_dropped(run_id);
                let end = self.ended(run_id, Phase::Done, None).await;
                self.publish(Some(end)).await;
                return Ok(());
            };
            if state.state == Phase::Interrupted && !state.capped {
                state.error = Some(reason);
            }
            save(&state)?;
            self.publish(None).await;
            return Ok(());
        }
        // Parada pelo dono ou pelo teto: só o Continuar a põe para andar.
        if boots || state.state != Phase::Interrupted || state.capped {
            save(&state)?;
            self.publish(None).await;
            return Ok(());
        }
        if self.launcher.get().is_none() {
            return Err(ServiceError::Unavailable);
        }
        if let Some(run_id) = marked {
            return Err(ServiceError::Active { run_id });
        }
        self.relaunch(run_id, state).await
    }

    /// Grava quem está pausado e quem saiu, para a tela e para a queda. Quem chama segura a trava.
    fn save_board(&self, run_id: &str, control: &Control) -> Result<(), String> {
        let mut state = load_state(&self.root, run_id)?.unwrap_or_default();
        let board = control.board();
        (state.paused, state.dropped) = (board.paused, board.dropped);
        write_state(&self.root, run_id, &state)
    }

    /// Na subida: a rodada marcada ativa volta pelo caminho do `--resume`. Não volta quando a queda veio logo depois de
    /// outra retomada sem nenhuma execução nova: fica `interrupted`, com Continuar.
    pub async fn boot(self: &Arc<Self>) {
        let _gate = self.gate.lock().await;
        let pending = read_active(&self.root).filter(|run_id| self.active_id().as_deref() != Some(run_id));
        if let Some(run_id) = pending {
            match load_state(&self.root, &run_id) {
                Ok(state) => self.boot_run(run_id, state.unwrap_or_default()).await,
                // Sem o estado não se sabe se houve Parar nem de qual pedido ela é: não retoma nem grava por cima.
                Err(error) => self.settle(&run_id, None, &format!("{error}; a rodada não retoma sem ele")).await,
            }
        }
        // Conferência de caso marcada rodando é de um servidor que caiu.
        for mut check in authoring::all_states(&self.root).into_iter().filter(|check| check.state == CheckPhase::Running) {
            if locked(&self.checking).as_deref() == Some(check.check_id.as_str()) {
                continue;
            }
            check.state = CheckPhase::Interrupted;
            check.error = Some("o servidor parou no meio da conferência; confira de novo".to_owned());
            if let Err(error) = authoring::write_state(&self.root, &check) {
                eprintln!("hangar-server bench: {error}");
            }
        }
        self.booted.store(true, Ordering::Release);
        self.publish(None).await;
    }

    /// A rodada que a queda deixou marcada ativa, com o estado lido.
    async fn boot_run(self: &Arc<Self>, run_id: String, mut state: RunState) {
        match state.state {
            _ if self.launcher.get().is_none() => {
                self.settle(&run_id, Some(&mut state), "o servidor subiu sem como abrir sessões; use Continuar").await;
            }
            Phase::Running => {
                let recorded = recorded_count(&self.root, &run_id);
                if state.auto_resumes > 0 && state.recorded_at_resume.is_some_and(|before| recorded <= before) {
                    self.settle(&run_id, Some(&mut state),
                        "o servidor caiu de novo logo depois de retomar a rodada, sem nenhuma execução nova registrada; use Continuar").await;
                } else {
                    state.auto_resumes += 1;
                    state.recorded_at_resume = Some(recorded);
                    match write_state(&self.root, &run_id, &state) {
                        Ok(()) => self.launch(run_id, Kind::Resume),
                        Err(error) => self.settle(&run_id, Some(&mut state), &error).await,
                    }
                }
            }
            Phase::Stopping => self.launch(run_id, Kind::Cleanup),
            _ => clear_active(&self.root),
        }
    }

    /// Interrompe sem tarefa: as sobras fecham pelo nome, `active.json` sai e o fim vira aviso. Sem `state` (o
    /// ilegível), nada é gravado.
    async fn settle(&self, run_id: &str, state: Option<&mut RunState>, error: &str) {
        let error = self.close_orphans(run_id, error.to_owned()).await;
        if let Some(state) = state {
            state.state = Phase::Interrupted;
            state.capped = false;
            state.error = Some(error.clone());
            if let Err(error) = write_state(&self.root, run_id, state) {
                eprintln!("hangar-server bench: {error}");
            }
        }
        clear_active(&self.root);
        let end = self.ended(run_id, Phase::Interrupted, Some(&error)).await;
        self.publish(Some(end)).await;
    }

    /// Fecha as sobras sem retomar; as que não fecharam entram no motivo.
    async fn close_orphans(&self, run_id: &str, reason: String) -> String {
        let Some(launcher) = self.launcher.get().cloned() else { return reason };
        match launcher.close_orphans(self.root.clone(), run_id.to_owned()).await {
            Ok(open) => match unclosed_text(&self.root, run_id, &open) {
                Some(open) => format!("{reason}; {open}"),
                None => reason,
            },
            Err(error) => {
                eprintln!("hangar-server bench: {run_id}: as sobras não fecharam: {error}");
                reason
            }
        }
    }

    async fn ended(&self, run_id: &str, phase: Phase, error: Option<&str>) -> Finished {
        let kind = view::read_run(&self.root, run_id).ok().and_then(|run| record::kind_of(&run));
        let headline = if phase == Phase::Done && kind.is_none() { self.headline(run_id).await } else { None };
        Finished {
            run_id: run_id.to_owned(),
            state: phase,
            headline,
            error: error.map(str::to_owned),
            kind,
            serial: self.ends.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }

    fn launch(self: &Arc<Self>, run_id: String, kind: Kind) {
        let (cancel, cancel_rx) = watch::channel(false);
        let (ending, ended) = watch::channel(());
        let saved = read_state(&self.root, &run_id).unwrap_or_default();
        let control = Arc::new(Control::new(saved.paused, saved.dropped));
        let mut slot = locked(&self.active);
        *slot = Some(Active { run_id: run_id.clone(), cancel, task: None, control: control.clone(), ended });
        let me = self.clone();
        let task = tokio::spawn(async move {
            let _ending = ending;
            me.drive(run_id, kind, cancel_rx, control).await;
        });
        if let Some(active) = slot.as_mut() {
            active.task = Some(task);
        }
    }

    /// Larga a tarefa sem gravar nada, como a queda do servidor; volta quando ela já caiu (a trava solta).
    #[cfg(test)]
    pub(crate) async fn crash(&self) {
        let task = locked(&self.active).take().and_then(|active| active.task);
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
    }

    async fn drive(self: Arc<Self>, run_id: String, kind: Kind, cancel_rx: watch::Receiver<bool>, control: Arc<Control>) {
        let Some(launcher) = self.launcher.get().cloned() else {
            return self.finish(&run_id, Phase::Interrupted, Some("sem como abrir sessões".to_owned()), None).await;
        };
        let setup = self.setup();
        let prepared = match kind {
            Kind::New { allocated, selection, run } => {
                start::prepare(&setup, allocated, selection, &run).await.map(|(plan, lock)| (plan, lock, BTreeSet::new())).map_err(CapStop::plain)
            }
            Kind::Resume => match launcher.resume(setup, run_id.clone()).await {
                Ok(resumed) => self.budget(&run_id, resumed).await,
                Err(message) => Err(CapStop::plain(self.close_orphans(&run_id, format!("a retomada falhou: {message}")).await)),
            },
            Kind::Cleanup => {
                let error = match launcher.resume(setup, run_id.clone()).await {
                    // A que não fechou fica no motivo, como no Parar com a tarefa viva.
                    Ok(resumed) => unclosed_text(&self.root, &run_id, &resumed.leftovers.still_open),
                    Err(message) => Some(self.close_orphans(&run_id, format!("a retomada que fecha as sobras falhou: {message}")).await),
                };
                return self.finish(&run_id, Phase::Stopped, error, None).await;
            }
        };
        let (plan, lock, skip) = match prepared {
            Ok(prepared) => prepared,
            Err(stop) => return self.finish(&run_id, Phase::Interrupted, Some(stop.reason), stop.accepts).await,
        };
        let stop = cancel_rx.clone();
        let mut wait = cancel_rx;
        let cancel: Fut<()> = Box::pin(async move {
            if wait.wait_for(|stop| *stop).await.is_err() {
                std::future::pending::<()>().await;
            }
        });
        let run = launcher.run(plan.clone(), skip, cancel, cap_of(plan.clone(), self.pricing(), Vec::new()), control.clone());
        tokio::pin!(run);
        let mut board = control.subscribe();
        let mut tick = tokio::time::interval(self.progress_every);
        let outcome = loop {
            tokio::select! {
                outcome = &mut run => break outcome,
                _ = tick.tick() => self.publish(None).await,
                _ = board.changed() => {
                    let gate = self.gate.lock().await;
                    if let Err(error) = self.save_board(&run_id, &control) {
                        eprintln!("hangar-server bench: {run_id}: quem está pausado não gravou: {error}");
                    }
                    self.publish(None).await;
                    drop(gate);
                }
            }
        };
        drop(lock);
        // O Parar e o teto cortam execuções sem registro: o gasto delas entra no custo já no fim, não só no Continuar.
        if let Err(error) = self.account_lost(&run_id, plan.clone()).await {
            eprintln!("hangar-server bench: {run_id}: o gasto das execuções cortadas não gravou: {error}");
        }
        let stopped = *stop.borrow();
        let (phase, error, capped) = match outcome {
            Err(error) => (Phase::Interrupted, Some(format!("events.jsonl: {error}")), None),
            Ok(summary) => {
                let left_open = unclosed_text(&self.root, &run_id, &summary.left_open);
                if summary.interrupted && stopped {
                    (Phase::Stopped, left_open, None)
                } else if summary.interrupted {
                    (Phase::Interrupted, Some("a rodada foi interrompida".to_owned()), None)
                } else if let Some(stop) = summary.capped {
                    // As que estavam abertas na parada terminaram depois dela, e o gasto delas também entra no que Continuar aceita.
                    let stop = cap_of(plan.clone(), self.pricing(), Vec::new())().await.unwrap_or(stop);
                    (Phase::Interrupted, Some([Some(stop.reason), left_open].into_iter().flatten().collect::<Vec<_>>().join("; ")), stop.accepts)
                } else {
                    match self.pause_unsaved(&run_id, &control) {
                        Ok(None) => (Phase::Done, left_open, None),
                        Ok(Some(reason)) | Err(reason) => (Phase::Interrupted, Some([Some(reason), left_open].into_iter().flatten().collect::<Vec<_>>().join("; ")), None),
                    }
                }
            }
        };
        self.finish(&run_id, phase, error, capped).await;
    }

    /// Por que a passada que acabou não terminou a rodada. Quem tem página que o disco recusou fica pausado: a pessoa tenta
    /// de novo ou segue sem ele, e uma página que nunca grave não prende as outras.
    fn pause_unsaved(&self, run_id: &str, control: &Control) -> Result<Option<String>, String> {
        let dropped = control.board().dropped;
        let mut owing = unsaved_pages(&self.root, run_id, &dropped)?;
        for competitor in &owing {
            control.pause(competitor, UNSAVED_PAGE, true);
        }
        owing.extend(missing(&self.root, run_id, &dropped)?);
        let paused: Vec<Paused> = control.board().paused.into_iter().filter(|paused| owing.contains(&paused.competitor)).collect();
        left_to_do(&self.root, run_id, &paused, &dropped)
    }

    /// O fim já está gravado: a pasta que sobrou só vai para o log.
    fn clear_dropped(&self, run_id: &str) {
        let dropped = read_state(&self.root, run_id).map(|state| state.dropped).unwrap_or_default();
        if let Err(error) = forget_copies(&self.root, run_id, &dropped) {
            eprintln!("hangar-server bench: {run_id}: a cópia de quem saiu ficou no disco: {error}");
        }
    }

    /// Antes de retomar: o gasto das tentativas cortadas no meio entra na conta, e a rodada que já passou do teto (ou
    /// passaria com o que falta) não continua.
    async fn budget(&self, run_id: &str, resumed: Resumed) -> Result<(Arc<Plan>, RunLock, BTreeSet<String>), CapStop> {
        let Resumed { plan, lock, skip, .. } = resumed;
        let state = self.account_lost(run_id, plan.clone()).await.map_err(CapStop::plain)?;
        let (root, id, checked, pricing) = (self.root.clone(), run_id.to_owned(), plan.clone(), self.pricing());
        let (refusal, skip) = tokio::task::spawn_blocking(move || (over_budget(&root, &id, &checked, &state, &skip, &pricing), skip))
            .await
            .map_err(|error| CapStop::plain(error.to_string()))?;
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        Ok((plan, lock, skip))
    }

    /// Grava no `service.json` o gasto das tentativas cortadas que ele ainda não tem.
    async fn account_lost(&self, run_id: &str, plan: Arc<Plan>) -> Result<RunState, String> {
        let (root, id) = (self.root.clone(), run_id.to_owned());
        let found = tokio::task::spawn_blocking(move || unaccounted_lost(&root, &id, &plan)).await.map_err(|error| error.to_string())?;
        // Sob a trava e relendo o estado: o Parar que chegou durante a conta continua gravado.
        let _gate = self.gate.lock().await;
        let mut state = load_state(&self.root, run_id)?.unwrap_or_default();
        merge_lost(&mut state.lost, found);
        write_state(&self.root, run_id, &state)?;
        Ok(state)
    }

    /// `capped`: a parada que um limite novo resolve, com as execuções sem valor que ele aceita.
    async fn finish(&self, run_id: &str, phase: Phase, error: Option<String>, capped: Option<BTreeSet<String>>) {
        let _gate = self.gate.lock().await;
        let board = locked(&self.active).as_ref().filter(|active| active.run_id == run_id).map(|active| active.control.board());
        // O fim que não grava é anunciado como o que o disco mostra: interrompida, com Continuar.
        let (phase, error) = match load_state(&self.root, run_id) {
            Ok(saved) => {
                let mut state = saved.unwrap_or_default();
                state.state = phase;
                state.error = error;
                state.capped = capped.is_some();
                state.offered_unpriced = capped.unwrap_or_default();
                if let Some(board) = board {
                    (state.paused, state.dropped) = (board.paused, board.dropped);
                }
                match write_state(&self.root, run_id, &state) {
                    Ok(()) => (phase, state.error),
                    Err(error) => {
                        eprintln!("hangar-server bench: {error}");
                        (Phase::Interrupted, Some(format!("o fim da rodada não gravou: {error}")))
                    }
                }
            }
            Err(error) => {
                eprintln!("hangar-server bench: {error}");
                (Phase::Interrupted, Some(format!("{error}; o fim da rodada não gravou")))
            }
        };
        if phase == Phase::Done {
            self.clear_dropped(run_id);
        }
        if read_active(&self.root).as_deref() == Some(run_id) {
            clear_active(&self.root);
        }
        {
            let mut slot = locked(&self.active);
            if slot.as_ref().is_some_and(|active| active.run_id == run_id) {
                *slot = None;
            }
        }
        let end = self.ended(run_id, phase, error.as_deref()).await;
        self.publish(Some(end)).await;
    }

    async fn headline(&self, run_id: &str) -> Option<verdict::Headline> {
        let (root, id, live, pricing) = (self.root.clone(), run_id.to_owned(), self.live(run_id), self.pricing());
        tokio::task::spawn_blocking(move || {
            let saved = read_state(&root, &id);
            let loaded = view::load(&root, &id, saved.as_ref(), live, &pricing).ok()?;
            let names: BTreeMap<String, String> = loaded.summary.competitors.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
            let verdict = verdict::verdict(&loaded.report, None);
            Some(verdict::headline(&verdict, |id| names.get(id).cloned().unwrap_or_else(|| id.to_owned())))
        })
        .await
        .ok()
        .flatten()
    }

    /// `GET overview`.
    #[must_use]
    pub fn overview(&self) -> Value {
        let pricing = self.pricing();
        let ids = view::run_ids(&self.root);
        let mut runs = Vec::new();
        let (mut duels, mut requests) = (Vec::new(), Vec::new());
        let mut files = Vec::new();
        for run_id in &ids {
            let saved = read_state(&self.root, run_id);
            if let Ok(loaded) = view::load(&self.root, run_id, saved.as_ref(), self.live(run_id), &pricing) {
                match loaded.summary.kind {
                    Some(duel::REQUEST_KIND) => requests.push(duel::request::brief(&self.root, &loaded)),
                    Some(_) => duels.push(duel::store::brief(&self.root, &loaded)),
                    None => {}
                }
                files.push(loaded.run);
                runs.push(loaded.summary);
            }
        }
        let suites = view::suites(&files);
        let active_id = self.active_id().or_else(|| read_active(&self.root));
        let active = active_id.and_then(|id| runs.iter().find(|run| run.run_id == id && run.state.is_active()).cloned());
        // A interrompida que nenhuma rodada seguiu: a tela abre nela, com o Continuar.
        let interrupted = runs.first().filter(|run| active.is_none() && run.state == Phase::Interrupted).cloned();
        // O duelo tem lista e placar próprios.
        runs.retain(|run| run.kind.is_none());
        json!({"active": active, "interrupted": interrupted, "runs": runs, "duels": duels, "requests": requests, "suites": suites, "available": self.note_available()})
    }

    /// `GET runs/{id}`.
    ///
    /// # Errors
    ///
    /// Rodada desconhecida.
    pub fn run(&self, run_id: &str) -> Result<Value, ServiceError> {
        if !view::safe_id(run_id) {
            return Err(ServiceError::NotFound);
        }
        let saved = read_state(&self.root, run_id);
        let pricing = self.pricing();
        let loaded = view::load(&self.root, run_id, saved.as_ref(), self.live(run_id), &pricing).map_err(|_| ServiceError::NotFound)?;
        Ok(view::detail(&self.root, &loaded, &pricing))
    }

    /// `GET runs/{id}/execs/{exec_id}`.
    ///
    /// # Errors
    ///
    /// Rodada ou execução desconhecida.
    pub fn exec(&self, run_id: &str, exec_id: &str) -> Result<Value, ServiceError> {
        if !view::safe_id(run_id) || !view::safe_id(exec_id) {
            return Err(ServiceError::NotFound);
        }
        let run = view::read_run(&self.root, run_id).map_err(|_| ServiceError::NotFound)?;
        if record::is_duel(&run) {
            return Err(ServiceError::DuelBlind);
        }
        let hidden = crate::holdout::hidden(&run);
        if view::planned(&run).iter().any(|exec| exec.id == exec_id && hidden.contains(&exec.case)) {
            return Err(ServiceError::Hidden);
        }
        view::exec_detail(&self.root, &run, run_id, exec_id, &self.pricing()).ok_or(ServiceError::NotFound)
    }

    /// `GET competitors`.
    #[must_use]
    pub fn competitors(&self, suite: Option<&Path>, file: Option<&Path>) -> Value {
        newrun::competitors(&self.root, file, suite)
    }

    /// `POST competitors`: grava o competidor novo no arquivo e devolve como ele ficou.
    ///
    /// # Errors
    ///
    /// Campo inválido, nome ou combinação repetida, arquivo que não lê ou não grava.
    pub fn add_competitor(&self, request: &NewCompetitor) -> Result<Value, ServiceError> {
        let file = newrun::competitors_file(&self.root, request.file.as_deref());
        let added = {
            let _guard = locked(&self.roster);
            roster::add(&file, request).map_err(ServiceError::from)?
        };
        self.note_available();
        Ok(added)
    }

    /// `POST competitors/variant`: o competidor igual que já existe ou um novo com o nome montado aqui.
    ///
    /// # Errors
    ///
    /// Campo inválido, arquivo que não lê ou não grava.
    pub fn variant(&self, request: &VariantRequest) -> Result<Value, ServiceError> {
        let file = newrun::competitors_file(&self.root, request.file.as_deref());
        let found = {
            let (mut asked, now) = (locked(&self.roster), record::now_ts());
            let keep = asked.kept(self.drafts.competitors(), now);
            let found = roster::variant(&self.root, &file, &keep, request).map_err(ServiceError::from)?;
            asked.note(found["id"].as_str(), now);
            found
        };
        self.note_available();
        Ok(found)
    }

    /// `DELETE competitors/{id}`: só o competidor que nunca entrou numa rodada.
    ///
    /// # Errors
    ///
    /// Competidor desconhecido, que já rodou, ou arquivo que não grava.
    pub fn remove_competitor(&self, id: &str, file: Option<&Path>) -> Result<Value, ServiceError> {
        let file = newrun::competitors_file(&self.root, file);
        let _guard = locked(&self.roster);
        roster::remove(&self.root, &file, id).map_err(ServiceError::from)?;
        Ok(json!({"removed": id}))
    }

    /// A lista de cotas de agora, reusada por [`QUOTA_FRESH`].
    async fn quotas(&self) -> Result<Value, String> {
        if let Some((at, value)) = locked(&self.quotas).as_ref()
            && at.elapsed() < QUOTA_FRESH
        {
            return Ok(value.clone());
        }
        let launcher = self.launcher.get().cloned().ok_or("o servidor ainda não lê as cotas")?;
        let read = launcher.quotas().await?;
        *locked(&self.quotas) = Some((std::time::Instant::now(), read.clone()));
        Ok(read)
    }

    /// `POST estimate`: custo, tempo e semana de cada assinatura antes de começar.
    ///
    /// # Errors
    ///
    /// Pedido inválido.
    pub async fn estimate(self: &Arc<Self>, request: EstimateRequest) -> Result<Value, ServiceError> {
        let quotas = self.quotas().await;
        let me = self.clone();
        tokio::task::spawn_blocking(move || newrun::estimate(&me.root, &request, &me.pricing(), quotas))
            .await
            .map_err(|error| ServiceError::Io(error.to_string()))?
            .map_err(ServiceError::Invalid)
    }

    /// `GET draft`.
    ///
    /// # Errors
    ///
    /// Rascunho que não grava.
    pub fn draft(&self) -> Result<Value, ServiceError> {
        let draft = self.fresh_draft()?;
        serde_json::to_value(draft).map_err(|error| ServiceError::Io(error.to_string()))
    }

    /// A rodada começou e o rascunho não girou: o próximo Começar devolveria a mesma rodada.
    fn rotate_draft(&self, used: &str) {
        if let Err(error) = self.drafts.rotate(used) {
            eprintln!("hangar-server bench: {error}; o request_id gira na próxima leitura do rascunho");
        }
    }

    /// O rascunho com ids que nenhuma rodada usou: o giro que não gravou é refeito aqui.
    fn fresh_draft(&self) -> Result<draft::Draft, ServiceError> {
        let draft = self.drafts.get().map_err(ServiceError::Io)?;
        let taken: BTreeSet<String> = view::run_ids(&self.root).iter().filter_map(|run_id| read_state(&self.root, run_id)?.request_id).collect();
        let used: Vec<String> = [draft.request_id.clone(), draft.duel_request_id.clone(), draft.ask_request_id.clone()].into_iter().filter(|id| taken.contains(id)).collect();
        if used.is_empty() {
            return Ok(draft);
        }
        for id in &used {
            self.drafts.rotate(id).map_err(ServiceError::Io)?;
        }
        self.drafts.get().map_err(ServiceError::Io)
    }

    /// `PUT draft`: grava só sobre a versão que quem pede leu.
    ///
    /// # Errors
    ///
    /// Versão velha (com o rascunho de agora), parte grande demais ou rascunho que não grava.
    pub fn put_draft(&self, update: DraftUpdate) -> Result<Value, ServiceError> {
        let as_value = |draft: draft::Draft| serde_json::to_value(draft).unwrap_or_default();
        self.fresh_draft()?;
        let put = {
            let mut asked = locked(&self.roster);
            let mut cited = self.drafts.competitors();
            let put = self.drafts.put(update);
            if put.is_ok() {
                cited.extend(self.drafts.competitors());
                asked.saved(&cited, record::now_ts());
            }
            put
        };
        match put {
            Ok(draft) => {
                self.note_available();
                Ok(as_value(draft))
            }
            Err(PutError::Conflict(now)) => Err(ServiceError::Conflict(as_value(now))),
            Err(PutError::TooLarge) => Err(ServiceError::TooLarge),
            Err(PutError::Io(message)) => Err(ServiceError::Io(message)),
        }
    }
}

impl Service {
    fn suite_at(path: &Path) -> Result<crate::suite::Suite, ServiceError> {
        crate::generate::config_suite_at(path).map_err(ServiceError::Missing)
    }

    /// A rodada mais nova da suíte, lida como a tela a vê.
    fn latest_of(&self, suite: &crate::suite::Suite) -> Option<view::Loaded> {
        let run_id = self.run_ids_of(suite).next()?;
        self.loaded(&run_id)
    }

    /// As rodadas da suíte, a mais nova primeiro.
    fn run_ids_of(&self, suite: &crate::suite::Suite) -> impl Iterator<Item = String> + use<> {
        start::runs_of(&self.root, &suite.dir).into_iter().map(|(run_id, _)| run_id)
    }

    fn loaded(&self, run_id: &str) -> Option<view::Loaded> {
        let saved = read_state(&self.root, run_id);
        view::load(&self.root, run_id, saved.as_ref(), self.live(run_id), &self.pricing()).ok()
    }

    /// `GET suites/cases`.
    ///
    /// # Errors
    ///
    /// Suíte que não lê.
    pub fn suite_cases(&self, suite: &Path) -> Result<Value, ServiceError> {
        let suite = Self::suite_at(suite)?;
        let latest = self.latest_of(&suite);
        Ok(cases::listing(&suite, latest.as_ref(), &self.reviews, &start::remembered_repos(&self.root, &suite.dir, None)))
    }

    /// `GET suites/case`: pedido e testes escondidos de um caso.
    ///
    /// # Errors
    ///
    /// Suíte ou caso que não existe.
    pub fn suite_case(&self, suite: &Path, case: &str) -> Result<Value, ServiceError> {
        Ok(cases::case_detail(&Self::suite_at(suite)?, case)?)
    }

    /// Manter: o teste que todos erraram sai da revisão; a suíte não muda.
    ///
    /// # Errors
    ///
    /// Suíte que não lê ou revisão que não grava.
    pub fn keep_test(&self, request: &ReviewRequest, now: cases::Now) -> Result<Value, ServiceError> {
        let suite = Self::suite_at(&request.suite)?;
        self.reviews.keep(&suite, &request.case, &request.test, now)?;
        Ok(json!({"case": request.case, "test": request.test, "kept": true}))
    }

    /// Tirar este teste: sai do `case.toml` da suíte, com cópia do original e linha no registro do caso.
    ///
    /// # Errors
    ///
    /// Caso ou teste que não existe, último teste novo do caso, rodada da suíte por terminar ou arquivo que não grava.
    pub async fn drop_test(self: &Arc<Self>, request: &ReviewRequest, now: cases::Now) -> Result<Value, ServiceError> {
        // Numa tarefa solta: o cliente que cai no meio soltaria a trava com a remoção ainda gravando.
        let (me, request) = (self.clone(), request.clone());
        tokio::spawn(async move {
            // Sob a trava do Começar e do Continuar: nenhuma rodada da suíte começa entre a conferência e a gravação.
            let _gate = me.gate.lock().await;
            let blocking = me.clone();
            tokio::task::spawn_blocking(move || blocking.drop_test_now(&request, now)).await.unwrap_or_else(|error| Err(ServiceError::Io(error.to_string())))
        })
        .await
        .map_err(|error| ServiceError::Io(error.to_string()))?
    }

    fn drop_test_now(&self, request: &ReviewRequest, now: cases::Now) -> Result<Value, ServiceError> {
        let suite = Self::suite_at(&request.suite)?;
        // Qualquer rodada da suíte que o Continuar ainda refaz, não só a mais nova.
        if let Some(loaded) = self.run_ids_of(&suite).filter_map(|run_id| self.loaded(&run_id)).find(|loaded| cases::unfinished(&loaded.summary)) {
            return Err(ServiceError::RunUnfinished { run_id: loaded.summary.run_id.clone() });
        }
        let latest = self.latest_of(&suite);
        let reason = match request.reason.as_deref().map(str::trim).filter(|reason| !reason.is_empty()) {
            Some(reason) => reason.to_owned(),
            None => match latest {
                Some(loaded) => format!("todos os competidores erraram este teste na rodada {}", loaded.summary.run_id),
                None => "tirado na revisão dos casos".to_owned(),
            },
        };
        Ok(self.reviews.drop_test(&suite, &request.case, &request.test, &reason, now)?)
    }

    /// `POST cases/check`: confere o caso escrito numa tarefa do servidor e volta já, com o id; uma por vez.
    ///
    /// # Errors
    ///
    /// Outra conferência rodando ou pedido inválido.
    pub async fn start_check(self: &Arc<Self>, request: CaseRequest) -> Result<String, ServiceError> {
        let check_id = authoring::new_check_id();
        {
            let mut slot = locked(&self.checking);
            if let Some(running) = slot.as_ref() {
                return Err(ServiceError::CheckActive { check_id: running.clone() });
            }
            *slot = Some(check_id.clone());
        }
        let slot = CheckSlot(self.clone());
        let me = self.clone();
        let id = check_id.clone();
        let planned = tokio::task::spawn_blocking(move || {
            let remembered = start::remembered_repos(&me.root, &request.suite, None).remove(&request.repo);
            let state = authoring::plan(id, request, remembered).map_err(ServiceError::Invalid)?;
            let work_root = me.work_root.clone().map_or_else(|| record::work_root(&me.root), Ok).map_err(ServiceError::Io)?;
            authoring::write_state(&me.root, &state).map_err(ServiceError::Io)?;
            Ok::<_, ServiceError>((state, work_root))
        })
        .await
        .map_err(|error| ServiceError::Io(error.to_string()))??;
        let (state, work_root) = planned;
        let root = self.root.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let work = work_root.join(format!("check-{}", state.check_id));
            let end = authoring::run(&root, state, &work).await;
            if let Err(error) = authoring::write_state(&root, &end) {
                eprintln!("hangar-server bench: {error}");
            }
            let me = _slot.0.clone();
            drop(_slot);
            me.check_ended.send_replace(Some(end.check_id));
        });
        Ok(check_id)
    }

/// O id de cada conferência de caso que termina neste servidor.
    #[must_use]
    pub fn check_ended(&self) -> watch::Receiver<Option<String>> {
        self.check_ended.subscribe()
    }

    /// `GET cases/check[/{id}]`: a conferência pedida ou a mais nova; `null` sem nenhuma.
    ///
    /// # Errors
    ///
    /// Conferência desconhecida.
    pub fn check(&self, check_id: Option<&str>) -> Result<Value, ServiceError> {
        let state = match check_id {
            Some(id) => Some(authoring::read_state(&self.root, id).ok_or_else(|| ServiceError::Missing(format!("conferência {id} desconhecida")))?),
            None => authoring::all_states(&self.root).into_iter().next(),
        };
        let Some(mut state) = state else { return Ok(Value::Null) };
        let here = locked(&self.checking).as_deref() == Some(state.check_id.as_str());
        if state.state == CheckPhase::Running && !here && self.booted.load(Ordering::Acquire) {
            state.state = CheckPhase::Interrupted;
            state.error = Some("o servidor parou no meio da conferência; confira de novo".to_owned());
        }
        serde_json::to_value(state).map_err(|error| ServiceError::Io(error.to_string()))
    }

    /// `POST cases`: grava na suíte o caso que passou na conferência.
    ///
    /// # Errors
    ///
    /// Conferência desconhecida ou que não passou, caso que já existe na suíte ou arquivo que não grava.
    pub fn save_case(&self, check_id: &str) -> Result<Value, ServiceError> {
        let state = authoring::save(&self.root, check_id).map_err(|error| match error {
            SaveError::Missing => ServiceError::Missing(format!("conferência {check_id} desconhecida")),
            SaveError::NotChecked(message) => ServiceError::NotChecked(message),
            SaveError::Exists(path) => ServiceError::CaseExists(format!("{} já existe", path.display())),
            SaveError::Io(message) => ServiceError::Io(message),
        })?;
        serde_json::to_value(state).map_err(|error| ServiceError::Io(error.to_string()))
    }
}

fn same_attempt(a: &LostCost, b: &LostCost) -> bool {
    a.exec_id == b.exec_id && a.opened_ts.total_cmp(&b.opened_ts).is_eq()
}

/// Acrescenta as tentativas que `into` ainda não tem.
fn merge_lost(into: &mut Vec<LostCost>, found: impl IntoIterator<Item = LostCost>) {
    for lost in found {
        if !into.iter().any(|seen| same_attempt(seen, &lost)) {
            into.push(lost);
        }
    }
}

/// `lost` mais as partidas que falharam com uso e que ele ainda não tem: durante a rodada elas só estão nos eventos.
pub(crate) fn with_failed_starts(mut lost: Vec<LostCost>, events: &BTreeMap<String, view::ExecEvents>) -> Vec<LostCost> {
    merge_lost(&mut lost, events.iter().flat_map(|(exec_id, found)| {
        found.failed_starts.iter().map(|failed| {
            let source = if failed.usd.is_some() { "transcript" } else { "unknown" };
            LostCost { exec_id: exec_id.clone(), opened_ts: failed.opened_ts, usd: failed.usd, source: source.to_owned(), partial: failed.partial }
        })
    }));
    lost
}

/// As tentativas cortadas que o `service.json` ainda não conta, enquanto os arquivos delas existem.
pub(crate) fn unaccounted_lost(root: &Path, run_id: &str, plan: &Plan) -> Vec<LostCost> {
    let known = read_state(root, run_id).map(|state| state.lost).unwrap_or_default();
    lost_attempts(root, run_id, plan, &known)
}

/// Uma entrada por tentativa que abriu sessão e não virou registro (a que virou é a última da execução registrada),
/// fora as de `known`.
fn lost_attempts(root: &Path, run_id: &str, plan: &Plan, known: &[LostCost]) -> Vec<LostCost> {
    let events = view::read_exec_events(&plan.paths.events_file());
    let history = estimate::load_history(root, Some(run_id));
    let mut out = Vec::new();
    for exec in runner::plan_execs(plan) {
        let Some(found) = events.get(&exec.id) else { continue };
        for (opened_ts, transcript, failed) in found.unrecorded() {
            if known.iter().any(|lost| lost.exec_id == exec.id && lost.opened_ts.total_cmp(&opened_ts).is_eq()) {
                continue;
            }
            let competitor = &plan.competitors[exec.competitor];
            // A conversa com linha cortada daria de novo só a parte que se leu, com cara de inteira.
            let partial = failed.is_some_and(|failed| failed.partial);
            let usd = failed.and_then(|failed| failed.usd).or_else(|| {
                let path = Path::new(transcript.filter(|_| !partial)?);
                usage::read(competitor.harness, path, competitor.engine.is_some(), &plan.pricing).ok()?.cost.usd
            });
            let source = if usd.is_some() { "transcript" } else { "unknown" };
            let mut lost = LostCost { exec_id: exec.id.clone(), opened_ts, usd, source: source.to_owned(), partial };
            if lost.unpriced() {
                lost.assume(estimated(plan, &exec, &history));
            }
            out.push(lost);
        }
    }
    out
}

/// O gasto registrado mais o das tentativas cortadas, e as execuções que gastaram sem valor em US$.
fn spent(root: &Path, run_id: &str, lost: &[LostCost], pricing: &Pricing) -> Result<(f64, BTreeSet<String>), String> {
    let (run, execs, _) = report::load(&view::run_dir(root, run_id))?;
    let costs: BTreeMap<String, report::ExecCost> =
        view::records(&run, execs).into_iter().map(|(id, exec)| (id, report::exec_cost(&exec, pricing))).collect();
    let recorded: f64 = costs.values().filter_map(|cost| cost.usd).sum();
    let unpriced = costs.iter().filter(|(_, cost)| cost.unpriced()).map(|(id, _)| id.clone())
        .chain(lost.iter().filter(|lost| lost.unpriced()).map(|lost| lost.exec_id.clone()))
        .collect();
    Ok((recorded + lost.iter().filter_map(|lost| lost.usd).sum::<f64>(), unpriced))
}

/// Tira de `unpriced` as que a rodada já aceitou rodar ou deixar sem valor.
fn refused(mut unpriced: BTreeSet<String>, accepted: &BTreeSet<String>, run: &Value) -> BTreeSet<String> {
    if run["estimate"]["allow_unestimated"] == true {
        unpriced.clear();
    }
    unpriced.retain(|id| !accepted.contains(id));
    unpriced
}

/// O trecho que a parada pelo gasto ganha quando também há execução sem valor.
fn also_unpriced(refused: &BTreeSet<String>) -> String {
    if refused.is_empty() { String::new() } else { format!("; mais {} execução(ões) sem valor em US$, {ACCEPTS_UNPRICED}", refused.len()) }
}

/// O previsto de uma execução, pelo histórico das outras rodadas.
fn estimated(plan: &Plan, exec: &runner::Exec, history: &[estimate::Past]) -> Option<f64> {
    let pair = [(plan.cases[exec.case].id.clone(), plan.competitors[exec.competitor].clone())];
    estimate::estimate(&pair, history, &plan.pricing, 1).lines.first().and_then(|line| line.usd)
}

fn unread_spend(error: &str) -> CapStop {
    CapStop::plain(format!("o gasto da rodada não leu ({error}); com teto, nenhuma execução nova abre"))
}

const ACCEPTS_UNPRICED: &str = "que Continuar com um limite novo aceita";

/// Durante a rodada, antes de abrir cada execução: o motivo de parar a fila quando o gasto já chegou ao teto ou não dá
/// para conferir. A partida que falhou sem valor conta pelo `forecast` dela, como na retomada.
pub(crate) fn cap_reached(root: &Path, run_id: &str, pricing: &Pricing, extra: &[LostCost], forecast: impl Fn(&str) -> Option<f64>) -> Option<CapStop> {
    let run = match view::read_run(root, run_id) {
        Ok(run) => run,
        Err(error) => return Some(unread_spend(&error)),
    };
    let max = run["estimate"]["max_usd"].as_f64()?;
    let RunState { mut lost, accepted_unpriced: accepted, .. } = read_state(root, run_id).unwrap_or_default();
    merge_lost(&mut lost, extra.iter().cloned());
    let mut lost = with_failed_starts(lost, &view::read_exec_events(&view::run_dir(root, run_id).join("events.jsonl")));
    for lost in lost.iter_mut().filter(|lost| lost.unpriced()) {
        let forecast = forecast(&lost.exec_id);
        lost.assume(forecast);
    }
    let (spent, unpriced) = match spent(root, run_id, &lost, pricing) {
        Ok(found) => found,
        Err(error) => return Some(unread_spend(&error)),
    };
    let refused = refused(unpriced, &accepted, &run);
    let reason = if spent >= max {
        format!("teto de {} atingido ({} gastos até aqui){}", report::usd(max), report::usd(spent), also_unpriced(&refused))
    } else if refused.is_empty() {
        return None;
    } else {
        format!("o teto de {} não confere: {} execução(ões) gastaram sem valor em US$, {ACCEPTS_UNPRICED}", report::usd(max), refused.len())
    };
    Some(CapStop { reason, accepts: Some(refused) })
}

/// O teto novo do Continuar, no `run.json` que a retomada e o runner leem.
fn set_max_usd(root: &Path, run_id: &str, max: f64) -> Result<(), String> {
    let path = view::run_dir(root, run_id).join("run.json");
    let mut run = record::read_run_value(&path)?;
    run["estimate"]["max_usd"] = json!(max);
    let bytes = serde_json::to_vec_pretty(&run).map_err(|error| error.to_string())?;
    hangar_core::fs::atomic_write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// O motivo de não continuar, com o teto do `run.json`.
fn over_budget(root: &Path, run_id: &str, plan: &Plan, state: &RunState, skip: &BTreeSet<String>, pricing: &Pricing) -> Option<CapStop> {
    let unreadable = |error: String| Some(CapStop::plain(format!("o gasto da rodada não leu ({error}); com teto, a rodada não continua")));
    let run = match view::read_run(root, run_id) {
        Ok(run) => run,
        Err(error) => return unreadable(error),
    };
    let max = run["estimate"]["max_usd"].as_f64()?;
    let (spent, mut unpriced) = match spent(root, run_id, &state.lost, pricing) {
        Ok(found) => found,
        Err(error) => return unreadable(error),
    };
    let remaining: Vec<runner::Exec> = runner::plan_execs(plan).into_iter().filter(|exec| !skip.contains(&exec.id)).collect();
    let pairs: Vec<(String, crate::suite::Competitor)> =
        remaining.iter().map(|exec| (plan.cases[exec.case].id.clone(), plan.competitors[exec.competitor].clone())).collect();
    let forecast = estimate::estimate(&pairs, &estimate::load_history(root, Some(run_id)), pricing, 1);
    // A que falta e não tem base de previsão também não dá para conferir no teto.
    unpriced.extend(remaining.iter().zip(&forecast.lines).filter(|(_, line)| line.usd.is_none()).map(|(exec, _)| exec.id.clone()));
    let refused = refused(unpriced, &state.accepted_unpriced, &run);
    let reason = if spent >= max {
        format!(
            "o teto de {} já foi gasto ({} até aqui, contando as execuções cortadas no meio); a rodada não continua{}",
            report::usd(max),
            report::usd(spent),
            also_unpriced(&refused)
        )
    } else if spent + forecast.total_usd > max {
        format!(
            "o gasto até aqui ({}) mais o previsto para as {} execuções que faltam ({}) passa do teto de {}; a rodada não continua{}",
            report::usd(spent),
            remaining.len(),
            report::usd(forecast.total_usd),
            report::usd(max),
            also_unpriced(&refused)
        )
    } else if refused.is_empty() {
        return None;
    } else {
        format!(
            "o teto de {} não confere e a rodada não continua: {} execução(ões) sem valor em US$ (gasto sem preço ou previsão sem base), {ACCEPTS_UNPRICED}",
            report::usd(max),
            refused.len()
        )
    };
    Some(CapStop { reason, accepts: Some(refused) })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::grade::tests::toy::{self, Toy};
    use crate::runner::tests::{FAST, FakeDriver};

    struct Bed {
        toy: Toy,
        driver: Arc<FakeDriver>,
    }

    /// O caso de brinquedo com os competidores dados (`id`, modelo que diz o que a sessão falsa faz).
    fn bed(competitors: &[(&str, &str)]) -> Bed {
        let toy = toy::standard();
        let text: String = competitors
            .iter()
            .map(|(id, model)| format!("[[competitor]]\nid = \"{id}\"\nname = \"{id}\"\nharness = \"claude\"\nmodel = \"{model}\"\n\n"))
            .collect();
        std::fs::create_dir_all(toy.root.path().join("bench")).unwrap();
        std::fs::write(toy.root.path().join("bench").join("competitors.toml"), text).unwrap();
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        Bed { toy, driver }
    }

    impl Bed {
        fn root(&self) -> PathBuf {
            self.toy.root.path().join("bench")
        }

        /// Um servidor sobre a mesma pasta e o mesmo "servidor de sessões".
        fn service(&self) -> Arc<Service> {
            self.service_on(Arc::new(Launcher(self.driver.clone())))
        }

        fn service_on(&self, launcher: Arc<dyn Launch>) -> Arc<Service> {
            let path = self.toy.root.path();
            let service = Service::build(self.root(), Some(path.join("work")), FAST, false, Some(path.join("pricing")), Duration::from_millis(20));
            let _ = service.launcher.set(launcher);
            Arc::new(service)
        }

        fn transcript(&self, run_id: &str, competitor: &str) -> PathBuf {
            self.toy.root.path().join("transcripts").join(format!("bench-{}-TOY-1-{competitor}.jsonl", &run_id[..6]))
        }

        fn request(&self, request_id: &str, competitors: &[&str]) -> StartRequest {
            StartRequest {
                suite: self.toy.root.path().join("suite"),
                category: None,
                cases: Vec::new(),
                competitors: competitors.iter().map(|id| (*id).to_owned()).collect(),
                env: "clean".into(),
                repeat: 1,
                parallel: Some(1),
                max_usd: None,
                request_id: request_id.into(),
                repos: BTreeMap::from([("toy".to_owned(), self.toy.clone.clone())]),
                competitors_file: None,
                allow_unestimated: false,
                holdout: false,
            }
        }

        async fn hang_opened(&self) {
            tokio::time::timeout(Duration::from_secs(60), self.driver.hang_opened.notified()).await.expect("a sessão que trava abriu");
        }

        fn opened(&self) -> usize {
            self.driver.opened.lock().unwrap().len()
        }

        fn record(&self, run_id: &str, exec: &str) -> Option<Value> {
            let text = std::fs::read_to_string(view::run_dir(&self.root(), run_id).join("exec").join(exec).join("record.json")).ok()?;
            serde_json::from_str(&text).ok()
        }

        /// Começa `a` (resolve) e `b` (trava) e derruba o servidor com `b` aberta.
        async fn crash_mid_run(&self) -> String {
            let first = self.service();
            let run_id = first.start(self.request("r", &["a", "b"])).await.unwrap();
            self.hang_opened().await;
            first.crash().await;
            assert!(self.root().join(ACTIVE_FILE).exists(), "a rodada continua marcada ativa");
            assert_eq!(self.driver.live(), 1, "a queda deixa a sessão aberta");
            run_id
        }
    }

    /// As sessões do driver dos testes, com a rodada que nunca termina: o teste derruba o servidor no ponto que quer.
    struct Frozen {
        inner: Launcher<FakeDriver>,
        ran: Arc<tokio::sync::Notify>,
    }

    impl Launch for Frozen {
        fn run(&self, _plan: Arc<Plan>, _skip: BTreeSet<String>, _cancel: Fut<()>, _cap: Cap, _control: Arc<Control>) -> Fut<std::io::Result<Summary>> {
            let ran = self.ran.clone();
            Box::pin(async move {
                ran.notify_one();
                std::future::pending().await
            })
        }

        fn resume(&self, setup: Setup, run_id: String) -> Fut<Result<Resumed, String>> {
            self.inner.resume(setup, run_id)
        }

        fn quotas(&self) -> Fut<Result<Value, String>> {
            self.inner.quotas()
        }

        fn close_orphans(&self, root: PathBuf, run_id: String) -> Fut<Result<Vec<String>, String>> {
            self.inner.close_orphans(root, run_id)
        }
    }

    /// O próximo fim de `run_id` diferente de `after`.
    async fn next_end(service: &Service, run_id: &str, after: Option<&Finished>) -> Finished {
        let mut feed = service.subscribe();
        let wanted = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && Some(end) != after);
        let feed = tokio::time::timeout(Duration::from_secs(60), feed.wait_for(wanted)).await.expect("a rodada terminou").unwrap();
        feed.finished.clone().unwrap()
    }

    async fn finished(service: &Service, run_id: &str, phase: Phase) -> Finished {
        let mut feed = service.subscribe();
        let wanted = |feed: &Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == phase);
        let feed = tokio::time::timeout(Duration::from_secs(60), feed.wait_for(wanted)).await.expect("a rodada terminou").unwrap();
        feed.finished.clone().unwrap()
    }

    /// R1, R2 e R4: o pedido volta com a rodada andando; outra instância na mesma pasta lê o andamento real; só o
    /// pedido de parar para, e ele fecha a sessão viva.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_run_lives_in_its_own_task_reads_back_from_disk_and_stops_only_when_asked() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let service = bed.service();
        let run_id = service.start(bed.request("r1", &["a", "b"])).await.unwrap();
        bed.hang_opened().await;

        let fresh = bed.service();
        let overview = fresh.overview();
        let active = &overview["active"];
        assert_eq!(active["run_id"], run_id.as_str());
        assert_eq!((&active["state"], &active["done"], &active["total"]), (&json!("running"), &json!(1), &json!(2)));
        assert_eq!(active["running"][0]["exec_id"], "TOY-1__b");
        assert!(active["running"][0]["since_ts"].as_f64().is_some());
        assert_eq!(active["running"][0]["session"], format!("bench-{}-TOY-1-b", &run_id[..6]), "a tela abre a conversa por este nome");
        assert_eq!(overview["suites"][0]["name"], "brinquedo");
        let detail = fresh.run(&run_id).unwrap();
        let states: Vec<&str> = detail["execs"].as_array().unwrap().iter().map(|exec| exec["state"].as_str().unwrap()).collect();
        assert_eq!(states, ["done", "running"]);
        assert_eq!(detail["cases"][0]["title"], Value::Null, "o enunciado do brinquedo não tem título");
        drop(fresh);

        assert_eq!(bed.driver.live(), 1, "sair da tela não para nada");
        assert_eq!(service.stop("outra").await, Err(ServiceError::NotFound));
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
        assert_eq!(bed.driver.live(), 0, "parar fecha a sessão viva");
        assert!(bed.driver.closed().contains(&format!("bench-{}-TOY-1-b", &run_id[..6])));
        assert!(!bed.root().join(ACTIVE_FILE).exists());
        assert_eq!(service.stop(&run_id).await, Err(ServiceError::NotActive));
        let overview = service.overview();
        assert_eq!((&overview["active"], &overview["runs"][0]["state"], &overview["runs"][0]["done"]), (&Value::Null, &json!("stopped"), &json!(1)));
        let lost = read_state(&bed.root(), &run_id).unwrap().lost;
        assert_eq!(lost.iter().map(|lost| lost.exec_id.as_str()).collect::<Vec<_>>(), ["TOY-1__b"], "a execução cortada pelo Parar já conta no custo");
    }

    /// R3: dois começos ao mesmo tempo dão uma rodada só; o mesmo `request_id` devolve a mesma, até depois de ela parar.
    #[tokio::test(flavor = "multi_thread")]
    async fn one_run_per_server_and_the_same_request_returns_the_same_run() {
        let bed = bed(&[("a", "hang")]);
        let service = bed.service();
        let (first, second) = tokio::join!(service.start(bed.request("x", &["a"])), service.start(bed.request("y", &["a"])));
        let (run_id, refused) = match (first, second) {
            (Ok(run_id), Err(refused)) | (Err(refused), Ok(run_id)) => (run_id, refused),
            other => panic!("duas rodadas ou nenhuma: {other:?}"),
        };
        assert_eq!(refused, ServiceError::Active { run_id: run_id.clone() });
        let winner = read_state(&bed.root(), &run_id).unwrap().request_id.unwrap();
        let (again, twice) = tokio::join!(service.start(bed.request(&winner, &["a"])), service.start(bed.request(&winner, &["a"])));
        assert_eq!((again, twice), (Ok(run_id.clone()), Ok(run_id.clone())));
        assert_eq!(view::run_ids(&bed.root()), [run_id.clone()]);
        bed.hang_opened().await;
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
        assert_eq!(service.start(bed.request(&winner, &["a"])).await, Ok(run_id.clone()));
        assert_eq!(view::run_ids(&bed.root()).len(), 1);
    }

    /// R3 e R7: o `request_id` mora no rascunho do servidor. Dois cliques (ou dois aparelhos) mandam o dele e ganham a
    /// mesma rodada; só depois que ela começa o rascunho gira para o da próxima, e quem gravava sobre a versão velha
    /// recebe o conflito com a de agora.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_draft_request_id_starts_one_run_and_only_then_changes() {
        let bed = bed(&[("a", "hang")]);
        let service = bed.service();
        let draft = service.draft().unwrap();
        let request_id = draft["request_id"].as_str().unwrap().to_owned();
        assert_eq!(bed.service().draft().unwrap(), draft, "o outro aparelho lê o mesmo id");
        let saved = service.put_draft(serde_json::from_value(json!({"expected_revision": draft["revision"], "new_run": {"competitors": ["a"]}})).unwrap()).unwrap();
        assert_eq!(saved["request_id"], request_id.as_str(), "mudar a escolha não troca o id");
        let (first, second) = tokio::join!(service.start(bed.request(&request_id, &["a"])), service.start(bed.request(&request_id, &["a"])));
        let run_id = first.unwrap();
        assert_eq!(second.unwrap(), run_id);
        assert_eq!(view::run_ids(&bed.root()), [run_id.clone()]);
        let next = service.draft().unwrap();
        assert_ne!(next["request_id"], request_id.as_str(), "a rodada começou: a próxima ganha outro id");
        assert_eq!(next["new_run"]["competitors"], json!(["a"]), "as escolhas ficam");
        let stale = json!({"expected_revision": saved["revision"], "new_run": {"competitors": []}});
        let Err(ServiceError::Conflict(now)) = service.put_draft(serde_json::from_value(stale).unwrap()) else { panic!("sem conflito") };
        assert_eq!(now, next);
        assert_eq!(service.start(bed.request(&request_id, &["a"])).await, Ok(run_id.clone()), "o clique atrasado com o id velho");
        assert_eq!(service.draft().unwrap(), next);
        bed.hang_opened().await;
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
    }

    /// A retomada pelo terminal não grava o `service.json`: as tentativas cortadas que ele ainda não tem entram no
    /// teto pelo `extra`, e a mesma tentativa nos dois conta uma vez.
    #[test]
    fn the_cap_counts_cut_attempts_the_state_does_not_have_yet() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let run_dir = view::run_dir(root, "r");
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(run_dir.join("run.json"), json!({"run_id": "r", "created_ts": 1.0, "cases": [], "competitors": [], "estimate": {"max_usd": 1.0}}).to_string()).unwrap();
        let pricing = Pricing::load(&root.join("pricing"));
        let none = |_: &str| None;
        assert_eq!(cap_reached(root, "r", &pricing, &[], none), None);
        let cut = LostCost { exec_id: "A__c".into(), opened_ts: 5.0, usd: Some(1.5), source: "transcript".into(), partial: false };
        assert!(cap_reached(root, "r", &pricing, std::slice::from_ref(&cut), none).is_some_and(|stop| stop.accepts == Some(BTreeSet::new()) && stop.reason.contains("teto")));
        set_max_usd(root, "r", 2.0).unwrap();
        write_state(root, "r", &RunState { lost: vec![cut.clone()], ..RunState::default() }).unwrap();
        assert_eq!(cap_reached(root, "r", &pricing, &[cut], none), None, "a tentativa que o service.json já tem não conta de novo");
        let events = [
            json!({"event": "session_opened", "exec_id": "B__c", "ts": 6.0, "session": "s"}),
            json!({"event": "start_failed", "exec_id": "B__c", "ts": 7.0, "error": "x", "spent": true, "usd": 0.6}),
        ];
        std::fs::write(run_dir.join("events.jsonl"), events.each_ref().map(ToString::to_string).join("\n")).unwrap();
        assert!(cap_reached(root, "r", &pricing, &[], none).is_some_and(|stop| stop.reason.contains("teto")), "a partida que falhou com uso conta já na rodada");

        let seen = "B__c".to_owned();
        let unpriced = json!({"event": "start_failed", "exec_id": "B__c", "ts": 7.0, "error": "x", "spent": true, "usd": null});
        std::fs::write(run_dir.join("events.jsonl"), [&events[0], &unpriced].map(ToString::to_string).join("\n")).unwrap();
        assert_eq!(cap_reached(root, "r", &pricing, &[], |_| Some(0.1)), None, "com previsão, a partida sem valor conta por ela");
        assert!(cap_reached(root, "r", &pricing, &[], none).is_some_and(|stop| stop.accepts == Some(BTreeSet::from([seen.clone()]))), "sem previsão, a fila para");
        write_state(root, "r", &RunState { accepted_unpriced: BTreeSet::from([seen]), ..RunState::default() }).unwrap();
        assert_eq!(cap_reached(root, "r", &pricing, &[], none), None, "o já aceito não para de novo");
        let other = LostCost { exec_id: "C__c".into(), opened_ts: 8.0, usd: Some(0.1), source: "transcript".into(), partial: true };
        assert!(cap_reached(root, "r", &pricing, std::slice::from_ref(&other), none).is_some_and(|stop| stop.accepts == Some(BTreeSet::from(["C__c".to_owned()]))), "outra sem valor para");
        let again = LostCost { exec_id: "B__c".into(), ..other.clone() };
        assert_eq!(cap_reached(root, "r", &pricing, &[again], none), None, "outra tentativa da aceita não para: a segunda falha é que pausa o agente");
        // A tabela que passa a dar valor ao aceito não abre vaga para outro.
        assert!(cap_reached(root, "r", &pricing, std::slice::from_ref(&other), |id| (id == "B__c").then_some(0.1)).is_some());
        assert!(cap_reached(root, "r", &pricing, std::slice::from_ref(&other), |_| Some(0.01)).is_some(), "o que se leu passou do previsto e segue incompleto");
        let known = LostCost { usd: Some(3.0), ..other };
        assert!(cap_reached(root, "r", &pricing, &[known], |_| Some(0.1)).is_some_and(|stop| stop.reason.contains("atingido")), "a previsão não baixa o que se leu");
    }

    /// Outro aparelho gravou o rascunho sem o competidor que este ainda mostra: a troca seguinte não o apaga, nem o que
    /// nenhum rascunho gravou.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_variant_another_device_left_out_of_the_draft_stays_in_the_file() {
        let bed = bed(&[("a", "hang")]);
        let service = bed.service();
        let ask = |model: &str| {
            let made = service.variant(&serde_json::from_value(json!({"harness": "claude", "model": model, "model_label": model})).unwrap()).unwrap();
            made["id"].as_str().unwrap().to_owned()
        };
        let choose = |ids: &[&str]| {
            let revision = service.draft().unwrap()["revision"].clone();
            service.put_draft(serde_json::from_value(json!({"expected_revision": revision, "new_run": {"competitors": ids}})).unwrap()).unwrap();
        };
        let (left, unsaved) = (ask("m1"), ask("m2"));
        choose(&[&left]);
        choose(&[]);
        let last = ask("m3");
        let list = service.competitors(None, None);
        let has = |id: &str| list["competitors"].as_array().unwrap().iter().any(|c| c["id"] == id);
        assert_eq!((has(&left), has(&unsaved), has(&last)), (true, true, true), "{list}");
    }

    /// O giro do rascunho que não gravou depois de a rodada começar: a próxima leitura dá outro `request_id`, para o
    /// Começar seguinte não devolver a rodada que já foi.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_draft_whose_request_id_a_run_already_used_rotates_on_the_next_read() {
        let bed = bed(&[("a", "hang")]);
        let service = bed.service();
        let used = service.draft().unwrap()["request_id"].as_str().unwrap().to_owned();
        let run_dir = view::run_dir(&bed.root(), "rodada-feita");
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(run_dir.join("run.json"), json!({"run_id": "rodada-feita", "created_ts": 1.0}).to_string()).unwrap();
        write_state(&bed.root(), "rodada-feita", &RunState { request_id: Some(used.clone()), state: Phase::Done, ..RunState::default() }).unwrap();
        let next = service.draft().unwrap();
        assert_ne!(next["request_id"], used.as_str());
        assert_eq!(service.draft().unwrap(), next, "o id novo fica");
    }

    /// R5: o servidor cai no meio; o próximo retoma na subida pelo caminho do `--resume`, termina, e o gasto da
    /// execução cortada (lido do transcript dela) entra no custo da rodada.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_crash_mid_run_resumes_on_boot_and_counts_the_cut_execution() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        let next = bed.service();
        next.boot().await;
        finished(&next, &run_id, Phase::Done).await;
        assert_eq!(bed.driver.live(), 0);
        assert!(bed.record(&run_id, "TOY-1__a").is_some() && bed.record(&run_id, "TOY-1__b").is_some());
        assert!(!bed.root().join(ACTIVE_FILE).exists());
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!((state.state, state.auto_resumes, state.recorded_at_resume), (Phase::Done, 1, Some(1)));
        assert_eq!(state.lost.len(), 1, "{:?}", state.lost);
        assert_eq!((state.lost[0].exec_id.as_str(), state.lost[0].source.as_str()), ("TOY-1__b", "transcript"));
        let lost = state.lost[0].usd.unwrap();
        let recorded: f64 = ["TOY-1__a", "TOY-1__b"].iter().map(|exec| bed.record(&run_id, exec).unwrap()["cost"]["usd"].as_f64().unwrap()).sum();
        let summary = &next.overview()["runs"][0];
        assert!((summary["cost_usd"].as_f64().unwrap() - (recorded + lost)).abs() < 1e-9, "{summary}");
    }

    /// R5: retomada que falha deixa a rodada `interrupted` com o motivo; Continuar termina.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resume_that_fails_is_interrupted_and_continue_finishes_it() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let suite = bed.toy.root.path().join("suite");
        let moved = bed.toy.root.path().join("suite-fora");
        std::fs::rename(&suite, &moved).unwrap();
        let next = bed.service();
        next.boot().await;
        let end = finished(&next, &run_id, Phase::Interrupted).await;
        assert!(end.error.as_deref().unwrap_or_default().contains("a retomada falhou"), "{end:?}");
        assert!(!bed.root().join(ACTIVE_FILE).exists());
        let overview = next.overview();
        assert_eq!(overview["runs"][0]["state"], "interrupted");
        assert_eq!((&overview["interrupted"]["run_id"], &overview["interrupted"]["capped"]), (&json!(run_id), &json!(false)), "a tela abre nela, com Continuar");
        assert_eq!(bed.driver.live(), 0, "a sobra da queda fecha já na retomada que falhou, sem esperar o Continuar");

        next.resume(&run_id, None).await.unwrap();
        let again = next_end(&next, &run_id, Some(&end)).await;
        assert_eq!((again.state, &again.error), (Phase::Interrupted, &end.error));
        assert_ne!(again, end, "o mesmo fim de novo ainda é outro aviso");

        std::fs::rename(&moved, &suite).unwrap();
        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        next.resume(&run_id, None).await.unwrap();
        finished(&next, &run_id, Phase::Done).await;
        assert!(bed.record(&run_id, "TOY-1__b").is_some());
        assert_eq!(bed.driver.live(), 0, "a sobra da queda fechou na retomada");
        assert_eq!(next.resume(&run_id, None).await, Err(ServiceError::Finished));
    }

    /// Sem laço: a queda logo depois de uma retomada automática sem nenhuma execução nova não retoma de novo.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_crash_without_progress_does_not_resume_again() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let second = bed.service();
        second.boot().await;
        bed.hang_opened().await;
        second.crash().await;
        let opened = bed.opened();
        let third = bed.service();
        third.boot().await;
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!((state.state, state.auto_resumes), (Phase::Interrupted, 1));
        assert!(state.error.unwrap().contains("caiu de novo"));
        assert!(!bed.root().join(ACTIVE_FILE).exists());
        assert_eq!(bed.opened(), opened, "nenhuma sessão nova");
        assert_eq!(third.overview()["active"], Value::Null);
        assert_eq!(bed.driver.live(), 0, "a sobra da segunda queda fechou na subida");
        let end = third.subscribe().borrow().finished.clone().expect("a subida avisa a rodada interrompida");
        assert_eq!((end.run_id.as_str(), end.state), (run_id.as_str(), Phase::Interrupted));
        assert!(end.error.as_deref().unwrap_or_default().contains("caiu de novo"), "{end:?}");

        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        third.resume(&run_id, None).await.unwrap();
        finished(&third, &run_id, Phase::Done).await;
        assert_eq!(read_state(&bed.root(), &run_id).unwrap().auto_resumes, 0, "Continuar zera a conta");
    }

    /// O teto vale para a rodada inteira: o gasto de `a` sozinho cabe, mas com o da execução cortada passa, e a
    /// rodada não retoma.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_cap_counts_the_cut_execution_and_blocks_the_resume() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let spent = bed.record(&run_id, "TOY-1__a").unwrap()["cost"]["usd"].as_f64().unwrap();
        let run_file = view::run_dir(&bed.root(), &run_id).join("run.json");
        let mut run = record::read_run_value(&run_file).unwrap();
        run["estimate"]["max_usd"] = json!(spent * 1.5);
        std::fs::write(&run_file, run.to_string()).unwrap();
        let opened = bed.opened();
        let next = bed.service();
        next.boot().await;
        let end = finished(&next, &run_id, Phase::Interrupted).await;
        assert!(end.error.as_deref().unwrap_or_default().contains("teto"), "{end:?}");
        assert_eq!(bed.opened(), opened, "nada reabriu");
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!(state.lost.len(), 1);
        assert!(state.lost[0].usd.unwrap() > 0.0);
    }

    /// O teto vale durante a rodada: o gasto de `a` passa dele, `b` não abre e a rodada fica interrompida pelo teto.
    /// Continuar sem teto novo não segue; com um maior, termina.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_cap_stops_new_executions_mid_run_and_continue_takes_a_higher_one() {
        let bed = bed(&[("a", "solve"), ("b", "solve")]);
        let service = bed.service();
        let request = StartRequest { max_usd: Some(1e-6), allow_unestimated: true, ..bed.request("r", &["a", "b"]) };
        let run_id = service.start(request).await.unwrap();
        let end = finished(&service, &run_id, Phase::Interrupted).await;
        assert!(end.error.as_deref().unwrap_or_default().contains("teto de US$"), "{end:?}");
        assert_eq!(bed.opened(), 1, "b não abriu");
        assert!(bed.record(&run_id, "TOY-1__a").is_some() && bed.record(&run_id, "TOY-1__b").is_none());
        let shown = &service.overview()["interrupted"];
        assert_eq!((&shown["run_id"], &shown["capped"], &shown["max_usd"]), (&json!(run_id), &json!(true), &json!(1e-6)));
        assert!(shown["error"].as_str().unwrap().contains("atingido"), "{shown}");

        service.resume(&run_id, None).await.unwrap();
        let again = next_end(&service, &run_id, Some(&end)).await;
        assert!(again.state == Phase::Interrupted && again.error.as_deref().unwrap_or_default().contains("já foi gasto"), "{again:?}");
        assert_eq!(bed.opened(), 1, "sem teto novo nada abre");
        assert!(read_state(&bed.root(), &run_id).unwrap().capped);
        assert!(matches!(service.resume(&run_id, Some(f64::NAN)).await, Err(ServiceError::Invalid(_))));

        service.resume(&run_id, Some(1000.0)).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert!(bed.record(&run_id, "TOY-1__b").is_some());
        let overview = service.overview();
        assert_eq!((&overview["interrupted"], &overview["runs"][0]["max_usd"], &overview["runs"][0]["capped"]), (&Value::Null, &json!(1000.0), &json!(false)));
    }

    /// A conversa que só aparece na lista depois da abertura: o evento grava o caminho, e a retomada conta o gasto
    /// real da execução cortada, não a estimativa.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_transcript_shown_after_the_open_counts_the_cut_execution_by_its_real_cost() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        bed.driver.late_transcript.store(true, std::sync::atomic::Ordering::SeqCst);
        let first = bed.service();
        let run_id = first.start(bed.request("r", &["a", "b"])).await.unwrap();
        tokio::time::timeout(Duration::from_secs(60), bed.driver.hang_listed_twice.notified()).await.expect("a lista mostrou a sessão duas vezes");
        first.crash().await;
        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        let next = bed.service();
        next.boot().await;
        finished(&next, &run_id, Phase::Done).await;
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!(state.lost.len(), 1, "{:?}", state.lost);
        assert_eq!((state.lost[0].source.as_str(), state.lost[0].usd.is_some_and(|usd| usd > 0.0)), ("transcript", true));
    }

    /// O andamento, o teto, a retomada e o fim leem os registros fora do laço do servidor: num runtime de uma thread só,
    /// nenhuma leitura da rodada roda nela, do Começar ao Parar e do Continuar ao fim.
    #[tokio::test(flavor = "current_thread")]
    async fn the_run_reads_its_records_off_the_server_loop() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let service = bed.service();
        crate::on_loop::watch();
        let request = StartRequest { max_usd: Some(1000.0), allow_unestimated: true, ..bed.request("r", &["a", "b"]) };
        let run_id = service.start(request).await.unwrap();
        bed.hang_opened().await;
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        service.resume(&run_id, None).await.unwrap();
        let end = finished(&service, &run_id, Phase::Done).await;
        assert!(end.headline.is_some(), "{end:?}");
        assert_eq!(crate::on_loop::reads(), 0, "leitura dos registros no laço do servidor");
        let _ = service.overview();
        assert!(crate::on_loop::reads() > 0, "a conta vê a leitura feita nesta thread");
    }

    /// Espera o andamento publicado mostrar o que `wanted` pede da rodada ativa.
    async fn shown(service: &Service, wanted: impl Fn(&Value) -> bool) -> Value {
        let mut feed = service.subscribe();
        let feed = tokio::time::timeout(Duration::from_secs(60), feed.wait_for(|feed| wanted(&feed.event["active"]))).await.expect("o andamento chegou lá").unwrap();
        feed.event["active"].clone()
    }

    fn paused_ids(summary: &Value) -> Vec<&str> {
        summary["paused"].as_array().into_iter().flatten().filter_map(|paused| paused["competitor"].as_str()).collect()
    }

    /// Sem o `run.json` não se sabe o que falta: seguir sem o competidor é recusado e nada muda, em vez de fechar a rodada.
    #[tokio::test(flavor = "multi_thread")]
    async fn dropping_with_an_unreadable_run_does_not_finish_it() {
        let bed = bed(&[("a", "nothing"), ("b", "solve")]);
        bed.driver.refuse("nothing", usize::MAX);
        let service = bed.service();
        let run_id = service.start(bed.request("r", &["a", "b"])).await.unwrap();
        finished(&service, &run_id, Phase::Interrupted).await;
        std::fs::write(view::run_dir(&bed.root(), &run_id).join("run.json"), "{").unwrap();
        assert!(matches!(service.drop_competitor(&run_id, "a").await, Err(ServiceError::Io(_))));
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!((state.state, state.paused.len(), state.dropped.len()), (Phase::Interrupted, 1, 0));
    }

    /// O agente que não inicia não vira falha nem nota: os outros terminam, a rodada para esperando por ele, com o
    /// motivo, e o Tentar de novo a continua até o fim, com o veredito no resumo.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_waiting_only_for_a_paused_agent_stops_and_retry_finishes_it() {
        let bed = bed(&[("a", "nothing"), ("b", "solve")]);
        bed.driver.refuse("nothing", usize::MAX);
        let service = bed.service();
        let run_id = service.start(bed.request("r", &["a", "b"])).await.unwrap();
        let end = finished(&service, &run_id, Phase::Interrupted).await;
        assert!(end.error.as_deref().is_some_and(|error| error.contains("a conta não abriu")), "{end:?}");
        let detail = service.run(&run_id).unwrap();
        let summary = &detail["summary"];
        assert_eq!((&summary["done"], &summary["total"], &summary["failed"], paused_ids(summary)), (&json!(1), &json!(2), &json!(0), vec!["a"]), "{summary}");
        assert!(summary["paused"][0]["since_ts"].as_f64().is_some_and(|ts| ts > 0.0) && summary["cost_usd"].as_f64().is_some());
        assert_eq!((&detail["execs"][0]["state"], &summary["verdict"]), (&json!("queue"), &Value::Null), "{detail}");
        assert!(read_state(&bed.root(), &run_id).unwrap().lost.is_empty(), "quem não iniciou não gastou");
        assert_eq!(service.retry_competitor(&run_id, "b").await, Err(ServiceError::NotPaused));
        assert_eq!(service.retry_competitor("outra", "a").await, Err(ServiceError::NotFound));

        bed.driver.refuse("nothing", 0);
        let blocked = bed.root().join(ACTIVE_FILE);
        std::fs::create_dir(&blocked).unwrap();
        assert!(matches!(service.retry_competitor(&run_id, "a").await, Err(ServiceError::Io(_))));
        std::fs::remove_dir(&blocked).unwrap();
        assert_eq!(read_state(&bed.root(), &run_id).unwrap().paused.len(), 1, "o que não começou deixa a pausa para o pedido de novo");
        service.retry_competitor(&run_id, "a").await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert!(bed.record(&run_id, "TOY-1__a").is_some());
        assert_eq!(service.retry_competitor(&run_id, "a").await, Err(ServiceError::NotPaused));
        let detail = service.run(&run_id).unwrap();
        let summary = &detail["summary"];
        assert_eq!((&summary["paused"], &summary["done"]), (&json!([]), &json!(2)));
        assert_eq!(summary["verdict"], detail["verdict"]["all"]);
        let competitors: Vec<(&Value, &Value, &Value)> = summary["competitors"].as_array().unwrap().iter().map(|c| (&c["harness"], &c["effort"], &c["mean_pct"])).collect();
        assert_eq!(competitors, [(&json!("claude"), &Value::Null, &json!(0.0)), (&json!("claude"), &Value::Null, &json!(100.0))]);
    }

    /// Seguir sem ele: a rodada que só esperava por ele termina, e o que ele não fez não conta como falta.
    #[tokio::test(flavor = "multi_thread")]
    async fn dropping_the_paused_agent_ends_the_run_without_its_executions() {
        let bed = bed(&[("a", "nothing"), ("b", "solve")]);
        bed.driver.refuse("nothing", usize::MAX);
        let service = bed.service();
        let run_id = service.start(bed.request("r", &["a", "b"])).await.unwrap();
        finished(&service, &run_id, Phase::Interrupted).await;
        service.drop_competitor(&run_id, "a").await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert_eq!(service.drop_competitor(&run_id, "a").await, Err(ServiceError::NotPaused));
        let detail = service.run(&run_id).unwrap();
        let summary = &detail["summary"];
        assert_eq!((&summary["state"], &summary["done"], &summary["total"], &summary["error"]), (&json!("done"), &json!(1), &json!(1), &Value::Null), "{summary}");
        assert_eq!((&summary["paused"], &summary["dropped"]), (&json!([]), &json!(["a"])));
        assert_eq!(detail["report"]["competitors"][0]["missing_cases"], json!([]), "{detail}");
        assert_eq!(service.resume(&run_id, None).await, Err(ServiceError::Finished));
    }

    /// Com a rodada andando, o Tentar de novo devolve as execuções para a fila sem esperar os outros terminarem.
    #[tokio::test(flavor = "multi_thread")]
    async fn retry_during_the_run_puts_the_agent_back_in_the_queue() {
        let bed = bed(&[("a", "nothing"), ("b", "hang")]);
        bed.driver.refuse("nothing", usize::MAX);
        let service = bed.service();
        let run_id = service.start(StartRequest { parallel: Some(2), ..bed.request("r", &["a", "b"]) }).await.unwrap();
        bed.hang_opened().await;
        shown(&service, |active| paused_ids(active) == ["a"]).await;
        assert_eq!(bed.driver.opens_of("a"), 2);
        bed.driver.refuse("nothing", 0);
        service.retry_competitor(&run_id, "a").await.unwrap();
        let active = shown(&service, |active| active["done"] == 1).await;
        assert_eq!((&active["state"], &active["paused"]), (&json!("running"), &json!([])), "{active}");
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
    }

    /// A queda no meio guarda quem está pausado e quem saiu: a subida retoma só os outros.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_crash_keeps_the_paused_and_the_dropped() {
        let bed = bed(&[("a", "nothing"), ("c", "silent"), ("b", "hang")]);
        bed.driver.refuse("nothing", usize::MAX);
        bed.driver.refuse("silent", usize::MAX);
        let first = bed.service();
        let run_id = first.start(bed.request("r", &["a", "c", "b"])).await.unwrap();
        bed.hang_opened().await;
        shown(&first, |active| paused_ids(active) == ["a", "c"]).await;
        first.drop_competitor(&run_id, "c").await.unwrap();
        first.crash().await;
        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        let next = bed.service();
        next.boot().await;
        finished(&next, &run_id, Phase::Interrupted).await;
        let summary = next.run(&run_id).unwrap()["summary"].clone();
        assert_eq!((paused_ids(&summary), &summary["dropped"]), (vec!["a"], &json!(["c"])), "{summary}");
        assert_eq!((&summary["done"], &summary["total"]), (&json!(1), &json!(2)), "{summary}");
        assert_eq!((bed.driver.opens_of("a"), bed.driver.opens_of("c")), (2, 2), "nenhum dos dois abriu de novo");
    }

    /// Rodar só parte: os casos escolhidos são os da rodada; caso que não existe é recusado sem rodada nenhuma.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_of_the_chosen_cases_runs_only_them() {
        let bed = bed(&[("a", "solve")]);
        let service = bed.service();
        let unknown = StartRequest { cases: vec!["NADA-9".into()], ..bed.request("r0", &["a"]) };
        assert!(matches!(service.start(unknown).await, Err(ServiceError::Invalid(message)) if message.contains("NADA-9")));
        assert!(view::run_ids(&bed.root()).is_empty());
        let run_id = service.start(StartRequest { cases: vec!["TOY-1".into()], ..bed.request("r1", &["a"]) }).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        let summary = &service.overview()["runs"][0];
        assert_eq!((&summary["cases"], &summary["total"]), (&json!(["TOY-1"]), &json!(1)));
    }

    /// Novo competidor pela tela: grava no arquivo da bancada e já entra na lista; tirar só quem nunca rodou.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_competitor_added_on_screen_is_listed_and_removed_only_before_it_runs() {
        let bed = bed(&[("a", "solve")]);
        let service = bed.service();
        let request = |name: &str| NewCompetitor { harness: "claude".into(), model: "solve".into(), effort: Some("high".into()), account: None, name: name.into(), file: None };
        let made = service.add_competitor(&request("Novo")).unwrap();
        assert_eq!(made["id"], "novo");
        let listed = service.competitors(None, None);
        let ids: Vec<&str> = listed["competitors"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "novo"]);
        assert!(matches!(service.add_competitor(&request("novo")), Err(ServiceError::CompetitorExists(_))));
        let run_id = service.start(bed.request("r1", &["a"])).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert_eq!(service.remove_competitor("a", None), Err(ServiceError::CompetitorRan));
        assert_eq!(service.remove_competitor("novo", None).unwrap()["removed"], "novo");
        assert!(matches!(service.remove_competitor("novo", None), Err(ServiceError::Missing(_))));
        assert!(bed.root().join("competitors.toml.original").exists(), "a cópia do arquivo de antes");
    }

    /// O cliente que cai no meio do Começar não corta a reserva: a rodada parte, o mesmo pedido a encontra e outro
    /// pedido é recusado.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_whose_caller_drops_mid_reservation_still_launches() {
        let bed = bed(&[("a", "hang")]);
        let service = bed.service();
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let holder = {
            let service = service.clone();
            std::thread::spawn(move || {
                let _held = service.drafts.hold();
                held_tx.send(()).unwrap();
                let _ = go_rx.recv();
            })
        };
        held_rx.recv().unwrap();
        // Uma volta só: a reserva fica presa no rascunho, depois de gravar a rodada, e o pedido cai ali.
        let mut start = Box::pin(service.start(bed.request("r", &["a"])));
        tokio::select! {
            biased;
            done = &mut start => panic!("com o rascunho preso a reserva não termina: {done:?}"),
            () = std::future::ready(()) => {}
        }
        drop(start);
        go_tx.send(()).unwrap();
        holder.join().unwrap();
        bed.hang_opened().await;
        let run_id = view::run_ids(&bed.root()).pop().unwrap();
        assert_eq!(service.start(bed.request("r", &["a"])).await, Ok(run_id.clone()));
        assert_eq!(service.start(bed.request("outro", &["a"])).await, Err(ServiceError::Active { run_id: run_id.clone() }));
        service.stop(&run_id).await.unwrap();
        finished(&service, &run_id, Phase::Stopped).await;
    }

    /// Parar antes de a subida tratar a rodada fica gravado: a subida só fecha as sobras, sem retomar.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stop_before_boot_is_kept_and_the_boot_only_cleans_up() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let opened = bed.opened();
        let next = bed.service();
        assert_eq!(next.overview()["active"]["state"], "running", "antes da subida a rodada aparece andando");
        next.stop(&run_id).await.unwrap();
        assert_eq!(read_state(&bed.root(), &run_id).unwrap().state, Phase::Stopping);
        next.boot().await;
        finished(&next, &run_id, Phase::Stopped).await;
        assert_eq!(bed.opened(), opened, "nada reabriu");
        assert_eq!(bed.driver.live(), 0, "a sobra fechou");
    }

    /// `service.json` ilegível não é rodada nova: a subida não retoma nem grava o padrão por cima (o Parar e o
    /// `request_id` ficariam perdidos), fecha as sobras e deixa a rodada interrompida com o motivo; Continuar recusa.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unreadable_state_is_not_resumed_nor_overwritten() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let path = view::run_dir(&bed.root(), &run_id).join(STATE_FILE);
        let broken = "{\"request_id\": \"r\", \"state\": \"stopping\"";
        std::fs::write(&path, broken).unwrap();
        let opened = bed.opened();
        let next = bed.service();
        next.boot().await;
        let end = next.subscribe().borrow().finished.clone().expect("a subida avisa a rodada interrompida");
        assert_eq!((end.run_id.as_str(), end.state), (run_id.as_str(), Phase::Interrupted));
        assert!(end.error.as_deref().is_some_and(|error| error.contains(STATE_FILE)), "{end:?}");
        assert_eq!(bed.opened(), opened, "nada reabriu");
        assert_eq!(bed.driver.live(), 0, "a sobra fechou");
        assert!(!bed.root().join(ACTIVE_FILE).exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken, "nada gravado por cima");
        let shown = &next.overview()["runs"][0];
        assert_eq!(shown["state"], "interrupted", "{shown}");
        assert!(matches!(next.resume(&run_id, None).await, Err(ServiceError::Io(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken, "Continuar também não grava");
    }

    /// Tirar um teste espera a trava do Começar e do Continuar: nenhuma rodada da suíte começa entre a conferência e a
    /// gravação. Num runtime de uma thread, o `yield_now` deixa a tarefa do Tirar andar até onde ela para.
    #[tokio::test]
    async fn dropping_a_test_waits_for_the_start_gate() {
        let dir = tempfile::tempdir().unwrap();
        let body = crate::demo::write_suite(&dir.path().join("demo")).unwrap();
        let service = Arc::new(Service::build(dir.path().join("bench"), None, FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(50)));
        let request: ReviewRequest = serde_json::from_value(json!({"suite": body["suite"], "case": "DEMO-5", "test": "loja.demo_5::t4"})).unwrap();
        let now = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let held = service.gate.lock().await;
        let dropping = tokio::spawn({
            let service = service.clone();
            async move { service.drop_test(&request, now).await }
        });
        tokio::task::yield_now().await;
        assert!(!dropping.is_finished(), "com a trava presa, o Tirar espera");
        drop(held);
        let dropped = dropping.await.unwrap().unwrap();
        assert_eq!(dropped["removed"], json!(["loja.demo_5::t4"]));
    }

    /// Parar enquanto a retomada conta o gasto cortado: a conta não regrava `running` por cima, e a queda logo depois
    /// não retoma a rodada que o dono parou.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stop_during_the_lost_cost_count_stays_stopping() {
        use std::io::Write as _;
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        // A conversa de `b` vira um cano: a conta do gasto cortado para nela até o teste escrever.
        let transcript = bed.transcript(&run_id, "b");
        let text = std::fs::read(&transcript).unwrap();
        std::fs::remove_file(&transcript).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&transcript).status().unwrap().success());
        let ran = Arc::new(tokio::sync::Notify::new());
        let next = bed.service_on(Arc::new(Frozen { inner: Launcher(bed.driver.clone()), ran: ran.clone() }));
        next.boot().await;
        let path = transcript.clone();
        let writer = tokio::task::spawn_blocking(move || std::fs::OpenOptions::new().write(true).open(path));
        let mut writer = tokio::time::timeout(Duration::from_secs(60), writer).await.expect("a conta abriu a conversa").unwrap().unwrap();
        next.stop(&run_id).await.unwrap();
        // A conta já abriu o cano; quem ler a conversa depois (a leitura do turno) acha o arquivo de volta.
        std::fs::remove_file(&transcript).unwrap();
        std::fs::write(&transcript, &text).unwrap();
        writer.write_all(&text).unwrap();
        drop(writer);
        tokio::time::timeout(Duration::from_secs(60), ran.notified()).await.expect("a rodada seguiu depois da conta");
        next.crash().await;
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!(state.state, Phase::Stopping, "o Parar continua gravado");
        assert_eq!(state.lost.len(), 1, "e o gasto cortado também");
        let opened = bed.opened();
        let last = bed.service();
        last.boot().await;
        finished(&last, &run_id, Phase::Stopped).await;
        assert_eq!(bed.opened(), opened, "a subida não retomou a rodada parada");
    }

    /// Começar que falha depois de reservar não deixa rodada: o mesmo pedido, de novo, começa uma de verdade.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_that_fails_after_reserving_leaves_no_run_behind() {
        let bed = bed(&[("a", "solve")]);
        let service = bed.service();
        // Pasta no lugar do arquivo: a marca da rodada ativa não grava.
        let blocker = bed.root().join(ACTIVE_FILE);
        std::fs::create_dir_all(blocker.join("x")).unwrap();
        assert!(matches!(service.start(bed.request("r", &["a"])).await, Err(ServiceError::Io(_))));
        assert!(view::run_ids(&bed.root()).is_empty(), "nenhuma rodada que nunca rodou");
        std::fs::remove_dir_all(&blocker).unwrap();
        let run_id = service.start(bed.request("r", &["a"])).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
        assert_eq!(view::run_ids(&bed.root()), [run_id]);
    }

    /// A rodada que o terminal está rodando: Continuar recusa, e ela não vira interrompida.
    #[tokio::test(flavor = "multi_thread")]
    async fn continue_refuses_a_run_the_terminal_is_running() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let dir = view::run_dir(&bed.root(), &run_id);
        std::fs::remove_file(dir.join(STATE_FILE)).unwrap();
        std::fs::remove_file(bed.root().join(ACTIVE_FILE)).unwrap();
        // Um processo vivo qualquer faz o papel do `hangar-server bench run`.
        let mut cli = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).spawn().unwrap();
        std::fs::write(dir.join("lock"), cli.id().to_string()).unwrap();
        let next = bed.service();
        next.boot().await;
        let refused = next.resume(&run_id, None).await;
        cli.kill().unwrap();
        cli.wait().unwrap();
        assert_eq!(refused, Err(ServiceError::Active { run_id: run_id.clone() }));
        assert!(read_state(&bed.root(), &run_id).is_none(), "nada gravado por cima da rodada do terminal");
    }

    /// Sem pasta que sirva, o começo recusa pelo clone e nada fica reservado; dizendo a pasta, ele anda.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_without_a_usable_clone_asks_for_the_folder() {
        let bed = bed(&[("a", "solve")]);
        let service = bed.service();
        let gone = StartRequest { repos: BTreeMap::from([("toy".to_owned(), bed.toy.root.path().join("gone"))]), ..bed.request("r", &["a"]) };
        let unknown = StartRequest { repos: BTreeMap::new(), ..bed.request("r", &["a"]) };
        let unread = StartRequest { repos: BTreeMap::from([("toy".to_owned(), bed.root())]), ..bed.request("r", &["a"]) };
        std::fs::create_dir_all(bed.root()).unwrap();
        for (request, folder) in [(gone, Some("gone".to_owned())), (unread, Some(bed.root().display().to_string())), (unknown, None)] {
            let refused = service.start(request).await;
            let Err(ServiceError::CloneMissing(message)) = refused else { panic!("{refused:?}") };
            assert!(message.contains("toy") && folder.is_none_or(|folder| message.contains(&folder)), "{message}");
        }
        assert!(view::run_ids(&bed.root()).is_empty());
        let run_id = service.start(bed.request("r", &["a"])).await.unwrap();
        finished(&service, &run_id, Phase::Done).await;
    }

    /// O nome da sessão diz o pedido e o agente: no duelo o motivo leva só o agente, também quando o id dele é o começo do
    /// de outro e quando o servidor pôs um final no nome.
    #[test]
    fn sessions_left_open_in_a_duel_are_told_by_the_agent_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = view::run_dir(dir.path(), "r1").join("run.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut run = json!({"format": crate::suite::FORMAT, "run_id": "r1", "cases": ["TOY"], "competitors": [{"id": "cc", "name": "Curto"}, {"id": "cc-max", "name": "Longo"}]});
        let open = [format!("{}-2", record::session_name("r1", "TOY", "cc-max", None)), record::session_name("r1", "TOY", "cc", None)];
        std::fs::write(&file, run.to_string()).unwrap();
        let text = unclosed_text(dir.path(), "r1", &open).unwrap();
        assert!(open.iter().all(|session| text.contains(session.as_str())), "a rodada de testes diz a sessão: {text}");
        run["kind"] = json!(crate::duel::KIND);
        std::fs::write(&file, run.to_string()).unwrap();
        let text = unclosed_text(dir.path(), "r1", &open).unwrap();
        assert!(text.ends_with("Longo, Curto") && !text.contains("TOY"), "{text}");
        assert_eq!(unclosed_text(dir.path(), "r1", &[]), None);
    }

    /// A queda antes do `prepare`: a retomada completa o `run.json` com o que a conferência da máquina grava.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resume_of_a_run_cut_before_prepare_completes_the_run_file() {
        let bed = bed(&[("a", "solve")]);
        let service = bed.service();
        let run = service.new_run(bed.request("r", &["a"])).unwrap();
        let mut selection = start::select(&bed.root(), &run).unwrap();
        let estimate = start::estimate_of(&bed.root(), &selection, 1, &service.pricing());
        let allocated = start::allocate(&bed.root(), &bed.toy.root.path().join("work"), &run, &mut selection, &estimate).unwrap();
        let run_id = allocated.paths.run_id.clone();
        write_state(&bed.root(), &run_id, &RunState::default()).unwrap();
        write_active(&bed.root(), &run_id).unwrap();
        drop(allocated);
        let file = view::run_dir(&bed.root(), &run_id).join("run.json");
        assert_eq!(record::read_run_value(&file).unwrap()["isolation_reason"], Value::Null, "a reserva ainda não conferiu a máquina");
        let next = bed.service();
        next.boot().await;
        finished(&next, &run_id, Phase::Done).await;
        let run = record::read_run_value(&file).unwrap();
        assert_eq!((&run["prepared"], &run["isolation"]), (&json!(true), &json!("none")));
        assert_eq!(run["isolation_reason"], "a máquina não foi conferida nesta rodada");
        assert_eq!(run["suite"]["commit"].as_str(), runner::suite_commit(&selection.suite.dir).await.0.as_deref());
    }

    /// Teto com gasto sem preço: a execução cortada sem conversa nem base não conta como zero; aceita sem estimativa,
    /// a rodada continua.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_cap_refuses_a_resume_with_spend_it_cannot_price_unless_accepted() {
        let bed = bed(&[("a", "solve"), ("b", "hang")]);
        let run_id = bed.crash_mid_run().await;
        let run_file = view::run_dir(&bed.root(), &run_id).join("run.json");
        let mut run = record::read_run_value(&run_file).unwrap();
        assert_eq!(run["estimate"]["allow_unestimated"], false, "o aceite fica no run.json");
        run["estimate"]["max_usd"] = json!(1000.0);
        std::fs::write(&run_file, run.to_string()).unwrap();
        std::fs::remove_file(bed.transcript(&run_id, "b")).unwrap();
        *bed.driver.override_model.lock().unwrap() = Some("solve".into());
        let opened = bed.opened();
        let next = bed.service();
        next.boot().await;
        let end = next_end(&next, &run_id, None).await;
        assert_eq!(end.state, Phase::Interrupted, "{end:?}");
        assert!(end.error.as_deref().unwrap_or_default().contains("sem valor em US$"), "{end:?}");
        assert_eq!(bed.opened(), opened, "nada reabriu");
        assert_eq!(read_state(&bed.root(), &run_id).unwrap().lost[0].source, "unknown");

        let state = read_state(&bed.root(), &run_id).unwrap();
        let offered = state.offered_unpriced;
        assert!(state.capped && offered.len() == 1, "a tela pede o limite novo: {offered:?}");
        next.resume(&run_id, Some(1000.0)).await.unwrap();
        finished(&next, &run_id, Phase::Done).await;
        let state = read_state(&bed.root(), &run_id).unwrap();
        assert_eq!((state.offered_unpriced, state.accepted_unpriced), (BTreeSet::new(), offered), "aceitou o que a parada mostrou");
    }

    /// A bancada aparece só para quem já usa: sem nada, não; o rascunho com uma suíte, o arquivo de competidores ou uma
    /// rodada ligam o `available` do evento e do overview.
    #[test]
    fn available_follows_a_draft_with_a_suite_the_competitors_file_and_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("bench");
        let fresh = || Service::build(root.clone(), None, FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(20));
        let service = fresh();
        let mut feed = service.subscribe();
        assert!(!service.available());
        assert_eq!(feed.borrow_and_update().event["available"], false);
        assert_eq!(service.overview()["available"], false);

        let draft = service.draft().unwrap();
        assert!(!service.available(), "abrir a Nova rodada grava o rascunho, mas ainda não é uso");
        let revision = draft["revision"].as_u64().unwrap();
        service.put_draft(DraftUpdate { expected_revision: revision, new_run: Some(json!({"suite": ""})), case: None, new_duel: None, new_request: None }).unwrap();
        assert!(!feed.has_changed().unwrap(), "suíte vazia não conta");
        service.put_draft(DraftUpdate { expected_revision: revision + 1, new_run: None, case: Some(json!({"suite": "/suites/demo"})), new_duel: None, new_request: None }).unwrap();
        assert!(feed.has_changed().unwrap(), "o rascunho com suíte republica o evento");
        assert_eq!(feed.borrow_and_update().event["available"], true);
        assert_eq!(fresh().overview()["available"], true, "outro servidor na mesma pasta lê o mesmo");
        std::fs::remove_file(root.join("draft.json")).unwrap();
        assert!(!fresh().available());

        std::fs::write(root.join("competitors.toml"), "").unwrap();
        assert!(fresh().available(), "o arquivo de competidores conta mesmo vazio");
        std::fs::remove_file(root.join("competitors.toml")).unwrap();

        std::fs::create_dir_all(root.join("runs").join("sem-registro")).unwrap();
        assert!(!fresh().available(), "pasta de rodada sem run.json não é rodada");
        std::fs::create_dir_all(root.join("runs").join("r1")).unwrap();
        std::fs::write(root.join("runs").join("r1").join("run.json"), "{}").unwrap();
        let service = fresh();
        assert_eq!(service.subscribe().borrow().event["available"], true, "a primeira notícia já diz");
    }

    #[test]
    fn a_run_made_outside_the_server_is_published_when_noted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("bench");
        let service = Service::build(root.clone(), None, FAST, false, Some(dir.path().join("pricing")), Duration::from_millis(20));
        let mut feed = service.subscribe();
        assert_eq!(feed.borrow_and_update().event["available"], false);
        std::fs::create_dir_all(root.join("runs").join("r1")).unwrap();
        std::fs::write(root.join("runs").join("r1").join("run.json"), "{}").unwrap();
        assert!(!feed.has_changed().unwrap(), "o disco mudou, mas ninguém releu");
        assert!(service.note_available());
        assert!(feed.has_changed().unwrap());
        assert_eq!(feed.borrow_and_update().event["available"], true);
        std::fs::remove_file(root.join("runs").join("r1").join("run.json")).unwrap();
        assert!(!service.note_available());
        assert_eq!(feed.borrow_and_update().event["available"], false, "apagar também se publica");
    }
}
