//! Descoberta, cache de resolução do transcript e retrato da lista. Falha volta com código, nunca
//! lista vazia.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use hangar_core::clock::wall_now;
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use hangar_api::session::{SessionRow, UsageWindow};
use serde_json::Value;

use super::classify::{CaptureSource, Classifier, Effect, Facts, MuxCapture};
use super::context::{self, ContextCache, ReadingInputs};
use super::discover::{self, Resolver};
use super::discover_other::{self, Dirs};
use super::capped;
use super::facts::{self as list_facts, FactsClient, ListFacts};
use super::facts_files::{self, HookStates};
use super::{local_facts, local_shortcuts, local_transfers};
use super::mux::{Mux, Pane};
use super::plan::PlanTracker;
use super::procs::{self, ChildrenMap, ProcessView};
use super::reply::ReplyCache;

/// Descoberta reaproveitada por quem pede dentro deste prazo (acima do tique de 1,5 s; criação,
/// fechamento e renomeação invalidam via `epoch`).
pub const DISCOVER_TTL: Duration = Duration::from_secs(3);
/// Retrato decorado servido sem produzir de novo (`list_sessions` do `api.py`).
pub const SNAPSHOT_TTL: Duration = Duration::from_secs(2);
/// Última lista boa que acha a sessão sem esperar a rodada em curso (transcript, pasta e vida mudam pouco).
const LOCATE_STALE: Duration = Duration::from_secs(5);
/// Sessão fora da lista por este tempo perde os caches por nome.
const FORGET_AFTER: Duration = Duration::from_secs(10);
/// Rodada da lista mais velha que isto não serve à limpeza das páginas: são vários tiques sem rodada.
const LIVE_FRESH: Duration = Duration::from_secs(15);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const CONFIG_DIRS_TTL: Duration = Duration::from_secs(30);
/// `git status` simultâneos da lista (`_git_pool`).
const GIT_SLOTS: usize = 4;

/// Falha da ponte: o código vai ao Python, que levanta (`mux_unavailable` vira `MuxIndisponivel`).
/// `detail` é código ou frase fixa, nunca saída de processo nem texto de conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListError { pub code: &'static str, pub detail: &'static str }

fn fail(code: &'static str, detail: &'static str) -> ListError { ListError { code, detail } }

/// O tique do `_ListRefresher`, contado do fim do trabalho.
pub(crate) const TICK: Duration = Duration::from_millis(1500);

/// Retrato do runtime das sessões sem terminal, por chave da sessão.
pub trait HeadlessSource: Send + Sync {
    fn snapshots(&self) -> BoxFuture<'_, BTreeMap<String, Value>>;
}

impl HeadlessSource for crate::runtime::gateway::RuntimeRegistry {
    fn snapshots(&self) -> BoxFuture<'_, BTreeMap<String, Value>> { Box::pin(self.list_snapshots_readonly()) }
}

/// Entradas do sistema: multiplexador, processos e diretórios efetivos resolvidos no Rust.
/// Sem pastas, a ponte recusa em vez de adivinhar onde cada provedor grava.
pub struct ListEnv {
    pub mux: Mux,
    pub capture_program: OsString,
    pub procs: Arc<dyn ProcessView>,
    pub dirs: Option<Dirs>,
}

/// Contexto da mesma descoberta fresca, sem produzir fatos nem estado decorado.
pub struct RuntimeContext {
    pub row:Option<SessionRow>,pub agent_pid:Option<u32>,pub panes:Vec<Pane>,pub children:Arc<ChildrenMap>,
    pub dirs:Dirs,pub config_dirs:Arc<Vec<PathBuf>>,
}

impl ListEnv {
    pub fn from_env() -> Self {
        let dirs = match super::dirs::system() {
            Ok(dirs) => Some(dirs),
            Err(code) => {
                tracing::error!(code, "pastas da lista ausentes ou inválidas");
                None
            }
        };
        Self { mux: Mux::default(), capture_program: "tmux".into(), procs: Arc::new(procs::SystemProcs::default()), dirs }
    }
}

/// `{"home", "claude", "codex_home", "pi_sessions", "omp_config", "omp_agent", "kimi_home"}`;
/// faltou um campo, nenhum vale.
pub fn parse_dirs(raw: &str) -> Option<Dirs> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let p = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    Some(Dirs { home: p("home")?, claude: p("claude")?, codex_home: p("codex_home")?, pi_sessions: p("pi_sessions")?,
        omp_config: p("omp_config")?, omp_agent: p("omp_agent")?, kimi_home: p("kimi_home")? })
}

/// Quantas listas do dono estão abertas no Rust (o hub).
#[derive(Clone, Default)]
pub struct ProduceFacts {
    pub owner_clients: u32,
}

/// Lista decorada e os fatos da mesma rodada (terminais de atalho, escondidas do dono), que o hub
/// entrega junto.
#[derive(Clone)]
pub struct Produced { pub rows: Arc<Vec<SessionRow>>, pub facts: Arc<ListFacts>,
    /// `false`: o estado de uma vida Pi/omp/Kimi ainda não foi comprovado nesta rodada.
    pub facts_ok: bool }

/// Últimas leituras boas do disco que podem falhar numa rodada: transferências e atalhos.
#[derive(Default)]
struct LocalLast { transfers: Option<local_transfers::Transfers>, shortcuts: Option<String>,
    /// A última leitura dos panes descartou linha: o que falta nela não prova ausência.
    panes_partial: bool }

struct Discovery { at: Instant, wall: f64, epoch: u64,
    /// Mapa de processos relido nesta descoberta, não o do cache de 3 s.
    fresh: bool, rows: Arc<Vec<SessionRow>>, agent_pids: Arc<HashMap<String, u32>>,
    panes: Arc<Vec<Pane>>, children: Arc<ChildrenMap>,
    /// Algum pane desta rodada ficou de fora da leitura.
    partial: bool }

struct Snapshot { at: tokio::time::Instant, epoch: u64, produced: Produced,
    /// Entradas da produção, para a rodada parcial; `None` quando nenhuma lista do dono está aberta.
    round: Option<Arc<Round>> }

/// O que a classificação e a decoração de uma rodada usaram além das linhas.
struct RoundInputs { agent_pids: Arc<HashMap<String, u32>>, targets: Arc<BTreeMap<String, String>>,
    headless: Option<BTreeMap<String, Value>>, facts: Arc<ListFacts>,
    /// Problema do runtime por sessão: o do sidecar sem terminal, o do ator do Rust com terminal.
    problems: BTreeMap<String, String> }

/// Uma produção inteira guardada: as linhas Claude como a descoberta e os fatos as deram, antes de
/// classificar, e as entradas. A rodada parcial reclassifica uma delas sem descobrir de novo.
struct Round { inputs: Arc<RoundInputs>, pre: Vec<SessionRow> }

/// Resultado da rodada acordada por arquivo.
pub enum Partial {
    /// Linhas reclassificadas e a lista inteira com elas.
    Done(Produced),
    /// Nenhuma linha conhecida mudou.
    Unchanged,
    /// Sem produção inteira guardada (ou ela venceu): só o tique serve.
    NeedsFull,
}

type Op<T> = Box<dyn FnOnce(&mut T) + Send>;

/// Valor que a produção segura durante I/O longa (captura de até 5 s, rabo de transcript) e que
/// criar, fechar e renomear sessão mudam sem esperar: a mudança entra numa fila curta e quem segura
/// o valor a aplica antes de soltar; com o valor livre, quem pediu aplica na hora.
struct Guarded<T> { value: Mutex<T>, ops: Mutex<Vec<Op<T>>> }

impl<T: Default> Default for Guarded<T> {
    fn default() -> Self { Self { value: Mutex::default(), ops: Mutex::default() } }
}

impl<T> Guarded<T> {
    /// Para quem lê e grava o valor; produções juntas esperam uma à outra aqui.
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut v = lock(&self.value);
        self.drain(&mut v);
        let out = f(&mut v);
        // O que chegou durante a I/O não espera a próxima rodada.
        self.drain(&mut v);
        out
    }

    fn drain(&self, v: &mut T) {
        let ops = std::mem::take(&mut *lock(&self.ops));
        for op in ops { op(v) }
    }

    /// Nunca espera a produção. A ordem dos pedidos é mantida.
    fn apply(&self, op: impl FnOnce(&mut T) + Send + 'static) {
        lock(&self.ops).push(Box::new(op));
        let held = match self.value.try_lock() {
            Ok(v) => Some(v),
            Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        };
        if let Some(mut v) = held { self.drain(&mut v); }
    }
}

/// O que a decoração das linhas Claude e de todas guarda entre rodadas.
#[derive(Default)]
struct Decor { context: ContextCache, agy: super::agy_context::AgyContextCache, replies: ReplyCache, limits: super::limit::LimitWatch, refusals: super::limit::LimitWatch, stops: super::limit::LimitWatch, tools: super::current_tool::ToolSource }

/// Marcadores junto da classificação: duas produções seguidas não releem tudo do zero.
#[derive(Default)]
struct Classify { classifier: Classifier, hooks: HookStates }

/// Caches que atravessam rodadas, por nome de sessão, cada um com a própria trava.
#[derive(Default)]
struct Caches {
    resolver: Guarded<Resolver>,
    decor: Guarded<Decor>,
    /// Trava própria: a rota de plano não espera a decoração inteira da rodada.
    plans: Guarded<PlanTracker>,
    classify: Guarded<Classify>,
    /// Último resumo de Git por pasta: a lista não espera o `git status` (`_git_ultimo`).
    git: Mutex<HashMap<String, (Value, Value)>>,
    /// Quando cada pasta teve o Git relido e com que atividade e versão de refs.
    git_gate: Mutex<HashMap<String, GitGate>>,
    config_dirs: Mutex<Option<(Instant, Arc<Vec<PathBuf>>)>>,
    /// Avisos de limite que a rodada viu, à espera do vigia da troca de conta.
    limits: Mutex<Vec<crate::runtime::gateway::LimitHit>>,
    refusals: Mutex<Vec<crate::runtime::gateway::AuthHit>>,
    /// Fins de turno do Claude com terminal, à espera da agenda de continuar depois da queda.
    stops: Mutex<Vec<hangar_auto_continue::StopHit>>,
    /// Contagem da fila de cada sessão, relida só quando o arquivo dela muda.
    queue: super::queue_count::QueueCounts,
    /// Custo das sessões Claude pelo servidor, calculado fora da rodada.
    costs: super::session_cost::SessionCosts,
    /// Esforço das sessões Claude, com o transcript lido fora da rodada.
    efforts: super::session_effort::SessionEfforts,
}

struct GitGate { at: Instant, fingerprint: Option<Vec<u128>> }

/// Pasta cujo Git a rodada pede.
struct GitDue { dir: String }

/// Edição de arquivo por fora de uma sessão não toca no índice nem nas refs: só este teto a vê.
const GIT_IDLE_REFRESH: Duration = Duration::from_secs(30);

/// Relê o Git quando refs/índice mudaram (`fingerprint`) ou pelo teto periódico ocioso.
/// Escritas no transcript (`last_activity`) não disparam `git status` + `git diff` a cada tique.
fn git_due(prev: Option<&GitGate>, fingerprint: &Option<Vec<u128>>, now: Instant) -> bool {
    prev.is_none_or(|g| &g.fingerprint != fingerprint
        || now.saturating_duration_since(g.at) >= GIT_IDLE_REFRESH)
}

fn git_fingerprint(dir: &str) -> Option<Vec<u128>> {
    hangar_workspace::git::fingerprint(&hangar_workspace::real(Path::new(dir)))
}

/// Pastas com Git a reler nesta rodada; a que saiu da lista sai do portão.
fn git_due_dirs(caches: &Caches, rows: &[SessionRow], now: Instant) -> Vec<GitDue> {
    let mut dirs: HashSet<&str> = HashSet::new();
    for row in rows {
        let dir = git_dir(row);
        if !dir.is_empty() { dirs.insert(dir); }
    }
    let mut gate = lock(&caches.git_gate);
    gate.retain(|d, _| dirs.contains(d.as_str()));
    dirs.into_iter().filter_map(|dir| {
        git_due(gate.get(dir), &git_fingerprint(dir), now).then(|| GitDue { dir: dir.to_owned() })
    }).collect()
}

pub struct ListBridge {
    env: Arc<ListEnv>,
    facts: FactsClient,
    local: Mutex<LocalLast>,
    shortcuts: local_shortcuts::Refresher,
    caches: Arc<Caches>,
    /// Retrato do runtime das sessões sem terminal; sem ele, a linha diz `list_runtime_absent`.
    runtime: std::sync::OnceLock<Arc<dyn HeadlessSource>>,
    /// Convites: a marca "compartilhada" sai da loja do Rust; sem ela, nenhuma linha é marcada.
    shares: std::sync::OnceLock<Arc<crate::share::ShareState>>,
    /// Tarefas agendadas: a marca da linha sai da lista que o motor publicou; sem ele, nenhuma linha é marcada.
    scheduled: std::sync::OnceLock<Arc<crate::scheduled_tasks::Service>>,
    /// Listas do dono abertas no hub: o retrato pedido de fora manda a mesma contagem, senão a
    /// pergunta ao Python alternaria de chave e a presença do app mudaria a cada pedido.
    owner_clients: AtomicU32,
    /// Última rodada em que cada nome estava na lista: sumido há `FORGET_AFTER`, os caches dele saem.
    seen: Mutex<HashMap<String, Instant>>,
    /// Trava assíncrona = um por vez: quem chega durante a varredura espera e reaproveita o resultado.
    discovery: tokio::sync::Mutex<Option<Discovery>>,
    snapshot: tokio::sync::Mutex<Option<Snapshot>>,
    /// Linhas da última produção boa, fora da trava: achar a sessão não espera a rodada em curso.
    last_good: Mutex<Option<(tokio::time::Instant, u64, Arc<Vec<SessionRow>>)>>,
    git_running: Arc<Mutex<std::collections::HashSet<String>>>,
    git_slots: Arc<tokio::sync::Semaphore>,
    epoch: AtomicU64,
    /// Fatos do estado empurrados pelo Python (`state.facts`), lidos pelo `Monitor`.
    pub state_facts: Arc<crate::state::facts::FactsStore>,
    /// Registros nativos rebaixados pela lista, lidos também pelo `Monitor`.
    pub demoted: Arc<crate::state::demote::Demoted>,
    /// Último estado de cada `Monitor` vivo: a lista o lê em vez de capturar o pane.
    pub published: Arc<crate::state::published::Published>,
    plugin_runtime: std::sync::OnceLock<Arc<crate::runtime::gateway::RuntimeRegistry>>,
    plugin_projection: Mutex<HashMap<String, (crate::interactions::InteractionBinding, hangar_api::state::StateEvent)>>,
    /// O `problema` de cada linha só sai depois de valer pelo prazo (`problem_gate`); o tique da lista reconfere.
    problems: Mutex<HashMap<String, crate::problem_gate::ProblemGate>>,
    shown: Arc<crate::problem_gate::Shown>,
    problem_hold_ms: std::sync::atomic::AtomicU64,
    tick_ms: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    test_plugins: Mutex<Option<BTreeMap<String, Result<crate::state::facts::PluginReading, String>>>>,
    #[cfg(test)]
    test_round: Mutex<Option<Arc<dyn Fn() -> futures_util::future::BoxFuture<'static, Result<Produced, ListError>> + Send + Sync>>>,
    /// Transcripts da última rodada do dono, para a limpeza das páginas; `None` = rodada incerta.
    live_jsonl: Mutex<Option<(Instant, HashSet<String>)>>,
    /// Pedidos de navegador do agente: a lista os publica, e sessão que acaba ou troca de nome os leva junto.
    pub nav: Arc<crate::nav_requests::store::NavStore>,
    /// Chaveiro desta máquina: a lista do dono publica o estado dele.
    pub keyring: Arc<crate::keyring::Keyring>,
    /// Etiquetas de máquina e contas: a lista do dono publica o evento `tags`.
    pub tags: crate::tags::Feed,
    /// Avisos da CLI ignorados nesta máquina: a lista do dono publica o evento `notice_ignores`.
    pub notice_ignores: crate::notice_ignores::Feed,
    /// Escolha de esconder as filhas: a lista do dono publica o evento `hide_children`.
    pub hide_children: crate::hide_children::Feed,
    /// Janelas flutuantes dos clientes do canal IPC externo: a lista do dono publica o evento `floats`.
    pub floats: hangar_ext_channel::FloatBoard,
    /// Revisão do trabalho das sessões: a lista do dono publica o evento `work_reviews` e consome o `changed`.
    pub work_review: std::sync::OnceLock<Arc<hangar_work_review::Engine>>,
}

/// Tarefa bloqueante que entrou em pânico: o hook já registrou onde; aqui fica qual operação.
fn joined(e: tokio::task::JoinError, detail: &'static str) -> ListError {
    tracing::error!(code = "list_task_failed", detail, panic = e.is_panic(), "ponte da lista: tarefa interrompida");
    fail("list_task_failed", detail)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl ListBridge {
    pub fn new(env: ListEnv, facts: FactsClient) -> Self {
        let (caches, demoted) = (Arc::<Caches>::default(), Arc::<crate::state::demote::Demoted>::default());
        caches.classify.with(|c| c.hooks.set_demoted(demoted.clone()));
        let nav = Arc::new(crate::nav_requests::store::NavStore::load(env.dirs.as_ref().map(|d| d.home.as_path())));
        Self { nav, keyring: Arc::new(crate::keyring::Keyring::system()), tags: Default::default(), notice_ignores: Default::default(), hide_children: Default::default(), floats: Default::default(), work_review: std::sync::OnceLock::new(), env: Arc::new(env), local: Mutex::default(), shortcuts: Default::default(), facts, caches, runtime: std::sync::OnceLock::new(),
            shares: std::sync::OnceLock::new(), scheduled: std::sync::OnceLock::new(), owner_clients: AtomicU32::new(0), seen: Mutex::default(),
            discovery: tokio::sync::Mutex::new(None),
            snapshot: tokio::sync::Mutex::new(None), last_good: Mutex::default(), git_running: Arc::default(),
            git_slots: Arc::new(tokio::sync::Semaphore::new(GIT_SLOTS)), epoch: AtomicU64::new(0),
            state_facts: Arc::default(), demoted, published: Arc::default(), live_jsonl: Mutex::default(),
            plugin_runtime: std::sync::OnceLock::new(), plugin_projection: Mutex::default(), problems: Mutex::default(), shown: Arc::default(),
            problem_hold_ms: std::sync::atomic::AtomicU64::new(if hangar_core::process::cargo_test_binary() { 0 } else { crate::problem_gate::HOLD.as_millis() as u64 }),
            tick_ms: std::sync::atomic::AtomicU64::new(TICK.as_millis() as u64),
            #[cfg(test)] test_plugins: Mutex::default(),
            #[cfg(test)] test_round: Mutex::default(),
        }
    }

    /// Rebaixamentos da rodada valem no cache Rust da lista e do Monitor, e no marcador em disco.
    fn demote(&self, effects: Vec<Effect>) {
        let sids: Vec<String> = effects.into_iter().map(|Effect::DemoteAwaiting { sid, ts }| {
            self.demoted.demote(&sid, ts);
            sid
        }).collect();
        if sids.is_empty() { return; }
        let Ok(dirs) = self.dirs() else { return };
        let caches = self.caches.clone();
        tokio::task::spawn_blocking(move || {
            let config_dirs = caches.config_dirs(&dirs);
            for sid in &sids { facts_files::demote_marker(&config_dirs, sid); }
        });
    }

    /// Uma vez, na montagem do estado: o custo das sessões Claude sai do índice dos custos.
    pub fn set_costs(&self, collector: Arc<crate::costs::collect::Collector>) {
        self.caches.costs.bind(collector);
    }

    /// Uma vez, na montagem do estado com `HANGAR_SHARES_FILE`.
    pub fn set_scheduled(&self, service: Arc<crate::scheduled_tasks::Service>) {
        let _ = self.scheduled.set(service);
    }

    pub fn set_shares(&self, share: Arc<crate::share::ShareState>) {
        let _ = self.shares.set(share);
    }

    /// Uma vez, na subida do servidor com o runtime de pé.
    pub fn set_runtime(&self, runtime: Arc<dyn HeadlessSource>) {
        if self.runtime.set(runtime).is_err() {
            tracing::warn!(code = "list_runtime_twice", "lista: retrato do runtime já ligado; o segundo fica de fora");
            self.facts.diag.report("rust.list_failed", "", "list_runtime_twice", "retrato do runtime ligado duas vezes; vale o primeiro");
        }
    }

    pub fn set_plugin_runtime(&self, runtime: Arc<crate::runtime::gateway::RuntimeRegistry>) {
        self.caches.classify.apply({ let runtime = runtime.clone(); move |c| c.classifier.set_plugin_runtime(runtime) });
        if self.plugin_runtime.set(runtime).is_err() {
            self.facts.diag.report("rust.list_failed", "", "list_plugin_runtime_twice", "fonte do plugin já ligada");
        }
    }

    pub fn set_permissions(&self, permissions: crate::state::permission::PermissionStore) {
        self.caches.classify.apply(move |c| c.classifier.set_permissions(permissions));
    }

    pub fn owner_clients(&self) -> u32 { self.owner_clients.load(Ordering::Relaxed) }

    async fn plugin_facts(&self, rows: &[SessionRow]) -> BTreeMap<String, Result<crate::state::facts::PluginReading, String>> {
        #[cfg(test)]
        if let Some(readings) = lock(&self.test_plugins).clone() { return readings; }
        // Sem terminal o cartão é o do canal nativo (retrato do runtime); o do plugin o motor recusaria.
        let jobs = rows.iter().filter(|row| row.provider == "claude" && !row.headless).map(|row| async {
            let read = match self.plugin_runtime.get() {
                // Sessão que ainda não foi aberta no Rust não tem pergunta segurada a projetar.
                Some(runtime) if !runtime.has_entry(None, &row.name).await => None,
                Some(runtime) => Some(crate::state::facts::plugin_reading(runtime, &row.name).await),
                None => Some(Err("list_plugin_source_absent".into())),
            };
            read.map(|read| (row.name.clone(), read))
        });
        futures_util::future::join_all(jobs).await.into_iter().flatten().collect()
    }

    /// Os subagentes que o plugin de cada sessão Claude diz rodando, lidos da memória.
    /// Falha conta 0 e vai ao aviso; plugin ainda não registrado (`erro_interacao_desatualizada`) ou desligado
    /// (`plugin_store_unavailable`) é o normal e fica calado.
    fn plugin_lives(&self, plugins: &BTreeMap<String, Result<crate::state::facts::PluginReading, String>>) -> super::subagents_count::PluginLives {
        let note = |name: Option<&str>, code: &str| {
            let expected = matches!(code, "erro_interacao_desatualizada" | "plugin_store_unavailable");
            if !expected && crate::warn_limit::allow(name, &format!("subagents_count:{code}")) {
                tracing::warn!(session = name.unwrap_or("-"), code, "lista: subagentes do plugin não lidos; a linha conta 0");
            }
        };
        let Some(registry) = self.plugin_runtime.get() else { return Default::default() };
        let store = match registry.plugin() {
            Ok(store) => store,
            Err(error) => { note(None, &error.code); return Default::default() }
        };
        let now = Instant::now();
        plugins.iter().filter_map(|(name, reading)| {
            let reading = reading.as_ref().map_err(|code| note(Some(name), code)).ok()?;
            let lives = store.running_agents(&reading.binding, now)
                .map_err(|error| note(Some(name), error.0)).ok()?;
            Some((name.clone(), lives))
        }).collect()
    }

    fn project_plugins(&self, rows: &mut [SessionRow], plugins: &BTreeMap<String, Result<crate::state::facts::PluginReading, String>>) {
        let mut previous = lock(&self.plugin_projection);
        for row in rows.iter_mut().filter(|row| row.provider == "claude") {
            let Some(reading) = plugins.get(&row.name) else { previous.remove(&row.name); continue };
            let reading = match reading {
                Ok(reading) => reading,
                Err(code) => { previous.remove(&row.name); set_unless_screen(row, code.clone()); continue },
            };
            if previous.get(&row.name).is_some_and(|(binding, _)| binding != &reading.binding) { previous.remove(&row.name); }
            let mut state = hangar_api::state::StateEvent { state: row.state.clone(), label: row.label.clone(), question: row.question.clone(),
                options: row.options.clone(), interaction_id: row.interaction_id.clone(), ..Default::default() };
            let projection = reading.facts.as_ref().map_err(Clone::clone).and_then(|local| {
                crate::state::facts::project_plugin_state(&mut state, &local.questions)?;
                if let Some(code) = row.problema.as_deref().filter(|code| *code == "list_capture_failed" || code.starts_with("askq_")) {
                    return Err(code.to_owned());
                }
                Ok(())
            });
            if let Err(code) = projection {
                if let Some((binding, trusted)) = previous.get(&row.name).filter(|(binding, _)| binding == &reading.binding) {
                    let _ = binding;
                    crate::state::facts::preserve_cards(&mut state, trusted);
                }
                set_unless_screen(row, code);
            }
            if reading.facts.is_ok() { previous.insert(row.name.clone(), (reading.binding.clone(), state.clone())); }
            row.state = state.state;
            // A travada é medida sobre "trabalhando"; a pergunta segurada pelo plugin a desfaz.
            if row.state != "working" { row.stalled = false; }
            row.label = state.label;
            row.question = state.question.or_else(|| state.codex_question.as_ref()
                .and_then(|question| question["questions"][0]["question"].as_str().map(str::to_owned)));
            row.options = state.options;
            row.interaction_id = state.interaction_id;
            // A pergunta que o plugin segura vai inteira, com o ID do formulário: o card a responde pelo `/answer`.
            if let Some(mut form) = state.codex_question {
                // O plugin guarda só o ID do pedido (`ask:<chamada>`) e as perguntas: a chamada e a marca de repasse, que o
                // retorno da filha procura, saem dele e do registro do hook da mesma chamada.
                if let Some(call) = form.get("request_id").and_then(Value::as_str).and_then(|id| id.strip_prefix("ask:"))
                    .filter(|call| !call.is_empty()).map(str::to_owned) {
                    if let Some(source) = row.jsonl.as_deref().and_then(|jsonl| crate::state::ask::source_of_call(std::path::Path::new(jsonl), &call)) {
                        form.insert("source".into(), source.into());
                    }
                    form.insert("tool_use_id".into(), call.into());
                }
                row.ask_form = Some(Value::Object(form));
            }
            if let Ok(local) = &reading.facts { row.pending_questions = row.pending_questions.max(local.questions.len().min(u32::MAX as usize) as u32); }
        }
    }

    /// Contagem do hub; o retrato pedido de fora vai com ela.
    pub fn set_owner_clients(&self, n: u32) { self.owner_clients.store(n, Ordering::Relaxed); }

    fn dirs(&self) -> Result<Dirs, ListError> {
        self.env.dirs.clone().ok_or(fail("list_dirs_missing", "pastas da lista ausentes"))
    }

    /// Pastas que acordam a lista do dono (`facts_files::state_dirs` de cada conta). Lê disco.
    pub fn watch_dirs(&self) -> Result<Vec<PathBuf>, ListError> {
        let dirs = self.dirs()?;
        Ok(facts_files::state_dirs(&self.caches.config_dirs(&dirs)))
    }

    pub fn env(&self) -> &Arc<ListEnv> { &self.env }

    /// Pastas das contas e as da lista, para o `Monitor` de estado. Lê disco (as pastas das contas
    /// ficam guardadas por 30 s): chamar fora do runtime.
    pub fn state_dirs_blocking(&self) -> Result<(Arc<Vec<PathBuf>>, Dirs), ListError> {
        let dirs = self.dirs()?;
        Ok((self.caches.config_dirs(&dirs), dirs))
    }

    pub fn invalidate_context(&self, name: &str) {
        let name = name.to_owned();
        self.caches.decor.apply(move |decor| decor.context.forget(&name));
        self.invalidate();
    }

    /// Pane do agente da sessão (`agent_pane::resolve`) pela descoberta compartilhada da lista.
    pub async fn agent_target(&self, name: &str) -> Result<Option<String>, ListError> {
        let (_, _, panes, children) = self.discovery(None).await?;
        let mine: Vec<Pane> = panes.iter().filter(|p| p.session == name).cloned().collect();
        let env = self.env.clone();
        tokio::task::spawn_blocking(move || crate::state::agent_pane::resolve(&mine, &children, &|pid| env.procs.argv(pid)))
            .await.map_err(|e| joined(e, "pane do agente interrompido"))
    }

    /// Os pids das sessões e os que a parada de servidor nunca sinaliza (`ports::of_session`), pela
    /// descoberta compartilhada e pelas chaves da lista publicada; `None` = a sessão não está na lista.
    pub(crate) async fn port_stop_pids(&self, name: &str) -> Result<Option<super::ports::StopFacts>, ListError> {
        let (rows, agent_pids, panes, children) = self.discovery(None).await?;
        if !rows.iter().any(|row| row.name == name) { return Ok(None); }
        let keys = super::ports::session_keys(&self.snapshot().await?.rows);
        let (dirs, name) = (self.dirs()?, name.to_owned());
        tokio::task::spawn_blocking(move || Some(super::ports::of_session(&rows, &panes, &agent_pids, &children, &dirs, keys, &name)))
            .await.map_err(|e| joined(e, "pids da sessão interrompidos"))
    }

    /// Mudança de membro ou de modo: a próxima pergunta não serve a lista de antes.
    pub fn invalidate(&self) { self.epoch.fetch_add(1, Ordering::SeqCst); }

    #[cfg(test)]
    pub(crate) fn test_epoch(&self) -> u64 { self.epoch.load(Ordering::SeqCst) }

    /// O rastreador de planos da lista, para as rotas de plano: o eleito é o mesmo da linha.
    /// Lê disco: chamar fora do executor assíncrono.
    pub fn with_plans<R>(&self, f: impl FnOnce(&mut PlanTracker) -> R) -> R { self.caches.plans.with(f) }

    /// Depois de gravar pin ou mover plano: a pasta é redescoberta, sem esperar a rodada em curso.
    pub fn forget_plans(&self, root: PathBuf) { self.caches.plans.apply(move |t| t.forget_root(&root)) }

    /// A linha da sessão pelo retrato e, faltando o nome (sessão criada agora, o retrato tem até 2 s),
    /// por uma rodada nova. Com as transferências nunca lidas, a linha que só elas mostram falta: aí a
    /// ausência não prova nada e volta `list_facts_unknown`.
    pub async fn find_row(&self, name: &str) -> Result<Option<SessionRow>, ListError> {
        let found = |rows: &[SessionRow]| rows.iter().find(|r| r.name == name).cloned();
        if self.snapshot.try_lock().is_err() && let Some(row) = self.recent_row(name, LOCATE_STALE) {
            return Ok(Some(row));
        }
        if let Some(row) = found(&self.snapshot().await?.rows) {
            return Ok(Some(row));
        }
        let produced = self.refresh().await?;
        match found(&produced.rows) {
            Some(row) => Ok(Some(row)),
            None if produced.facts.unknown => Err(fail("list_facts_unknown", "fatos da lista indisponíveis")),
            None => Ok(None),
        }
    }

    /// As linhas da última rodada boa, sem pedir outra; `None` antes da primeira.
    pub(crate) fn last_rows(&self) -> Option<Arc<Vec<SessionRow>>> { lock(&self.last_good).as_ref().map(|(_, _, rows)| rows.clone()) }

    /// A linha da última rodada boa, se nada foi invalidado desde então.
    pub(crate) fn recent_row(&self, name: &str, max_age: Duration) -> Option<SessionRow> {
        let epoch = self.epoch.load(Ordering::SeqCst);
        lock(&self.last_good).as_ref().filter(|(at, seen, _)| *seen == epoch && at.elapsed() < max_age)
            .and_then(|(_, _, rows)| rows.iter().find(|r| r.name == name).cloned())
    }

    /// `registry.list()`. `newer_than` (época em s) é a sessão criada há menos de 1 s: só vale uma
    /// descoberta que começou depois disso, com o mapa de processos relido.
    pub async fn discover(&self, newer_than: Option<f64>) -> Result<Arc<Vec<SessionRow>>, ListError> {
        Ok(self.discovery(newer_than).await?.0)
    }

    /// Contexto local da sessão, sem pedir os fatos de acesso/estado ao Python.
    pub async fn discovered_session(&self, name: &str) -> Result<Option<(SessionRow, Option<u32>)>, ListError> {
        let (rows, pids, _, _) = self.discovery(None).await?;
        Ok(rows.iter().find(|row| row.name == name).cloned().map(|row| (row, pids.get(name).copied())))
    }

    /// O pid do agente de cada sessão descoberta, por nome, numa leitura só da descoberta.
    pub async fn discovered_agent_pids(&self) -> Result<HashMap<String, u32>, ListError> {
        let (rows, pids, _, _) = self.discovery(None).await?;
        Ok(rows.iter().filter_map(|row| pids.get(&row.name).map(|pid| (row.name.clone(), *pid))).collect())
    }

    /// Como `discovered_session`, por uma rodada feita agora, sem descartar o retrato da lista.
    pub async fn fresh_session(&self, name: &str) -> Result<Option<(SessionRow, Option<u32>)>, ListError> {
        let (rows, pids, _, _) = self.discovery(Some(wall_now())).await?;
        Ok(rows.iter().find(|row| row.name == name).cloned().map(|row| (row, pids.get(name).copied())))
    }

    pub async fn runtime_context(&self,name:&str)->Result<RuntimeContext,ListError> {
        let (rows,pids,panes,children)=self.discovery(Some(wall_now())).await?;
        let dirs=self.dirs()?;let caches=self.caches.clone();let owned=dirs.clone();
        let config_dirs=tokio::task::spawn_blocking(move||caches.config_dirs(&owned)).await.map_err(|error|joined(error,"pastas da descoberta interrompidas"))?;
        Ok(RuntimeContext {row:rows.iter().find(|row|row.name==name).cloned(),agent_pid:pids.get(name).copied(),panes:panes.iter().filter(|pane|name.is_empty() || pane.session==name).cloned().collect(),children,dirs,config_dirs})
    }

    /// Linhas e panes de uma rodada feita agora, e se algum pane da MESMA rodada ficou de fora
    /// (a linha dele sumiu): a poda dos sidecars lê quem está vivo daqui.
    pub async fn live_round(&self) -> Result<(Arc<Vec<SessionRow>>, Arc<Vec<Pane>>, bool), ListError> {
        let (rows, _, panes, _, partial) = self.discovery_partial(Some(wall_now())).await?;
        Ok((rows, panes, partial))
    }

    async fn discovery(&self, newer_than: Option<f64>)
        -> Result<(Arc<Vec<SessionRow>>, Arc<HashMap<String, u32>>, Arc<Vec<Pane>>, Arc<ChildrenMap>), ListError> {
        let (rows, pids, panes, children, _) = self.discovery_partial(newer_than).await?;
        Ok((rows, pids, panes, children))
    }

    async fn discovery_partial(&self, newer_than: Option<f64>)
        -> Result<(Arc<Vec<SessionRow>>, Arc<HashMap<String, u32>>, Arc<Vec<Pane>>, Arc<ChildrenMap>, bool), ListError> {
        let mut slot = self.discovery.lock().await;
        let epoch = self.epoch.load(Ordering::SeqCst);
        if let Some(d) = slot.as_ref().filter(|d| d.epoch == epoch && match newer_than {
            Some(t) => d.fresh && d.wall > t,
            None => d.at.elapsed() < DISCOVER_TTL,
        }) {
            return Ok((d.rows.clone(), d.agent_pids.clone(), d.panes.clone(), d.children.clone(), d.partial));
        }
        let dirs = self.dirs()?;
        let (at, wall) = (Instant::now(), wall_now());
        let (panes, dropped) = self.env.mux.list_panes_checked().await.map_err(|e| fail("mux_unavailable", e.code))?;
        let partial = dropped.is_some();
        if let Some(p) = dropped {
            self.facts.diag.report("rust.list_discovery", &p.key, p.code, p.reason);
        }
        let panes = Arc::new(panes);
        // A vigia do Codex com terminal lê os mesmos panes a cada segundo: com estes à mão, ela não abre o programa.
        self.env.mux.share(at, panes.clone());
        let (env, caches, p) = (self.env.clone(), self.caches.clone(), panes.clone());
        let max_age = if newer_than.is_some() { Duration::ZERO } else { procs::CHILDREN_TTL };
        let (rows, agent_pids, children, problems) = tokio::task::spawn_blocking(move || {
            let children = env.procs.children(max_age).map_err(|_| fail("list_procs_unreadable", "mapa de processos ilegível"))?;
            let (rows, pids, problems) = caches.resolver.with(|r| run_discovery(&p, &*env.procs, &children, r, &dirs));
            Ok::<_, ListError>((Arc::new(rows), Arc::new(pids), children, problems))
        }).await.map_err(|e| joined(e, "descoberta interrompida"))??;
        for p in problems {
            self.facts.diag.report("rust.list_discovery", &p.key, p.code, p.reason);
        }
        self.flush_notes();
        // Junto da descoberta guardada: se esta falhasse antes daqui, a marca descreveria panes que ninguém usa.
        lock(&self.local).panes_partial = partial;
        // A validade conta do fim da descoberta: no psmux lento ela passa do `DISCOVER_TTL`, e quem esperou refaria.
        *slot = Some(Discovery { at: Instant::now(), wall, epoch, fresh: newer_than.is_some(), rows: rows.clone(), agent_pids: agent_pids.clone(),
            panes: panes.clone(), children: children.clone(), partial });
        Ok((rows, agent_pids, panes, children, partial))
    }

    /// Lista decorada para quem pergunta fora do tique do hub (`GET` do dono, vigia de travada,
    /// lista do convidado): o retrato de até 2 s (o do tique, com o hub de pé), senão produz na hora.
    pub async fn snapshot(&self) -> Result<Produced, ListError> {
        self.produce_kept(false).await
    }

    /// O tique do hub: produz sempre e deixa o retrato para quem pedir depois.
    pub async fn refresh(&self) -> Result<Produced, ListError> {
        self.produce_kept(true).await
    }

    async fn produce_kept(&self, fresh: bool) -> Result<Produced, ListError> {
        let mut slot = self.snapshot.lock().await;
        let epoch = self.epoch.load(Ordering::SeqCst);
        if let Some(s) = slot.as_ref().filter(|s| !fresh && s.epoch == epoch && s.at.elapsed() < SNAPSHOT_TTL) {
            return Ok(s.produced.clone());
        }
        let input = ProduceFacts { owner_clients: self.owner_clients.load(Ordering::Relaxed) };
        let done = self.round(&input).await;
        // Do fim da rodada: mais lenta que o `SNAPSHOT_TTL`, quem esperou por ela a refaria.
        let at = tokio::time::Instant::now();
        // A rodada parcial só parte da última produção que deu certo: sobre uma anterior, publicaria
        // lista velha por cima do erro.
        if let (true, Some(s)) = (done.is_err(), slot.as_mut()) { s.round = None; }
        let (produced, round) = done?;
        *lock(&self.last_good) = Some((at, epoch, produced.rows.clone()));
        *slot = Some(Snapshot { at, epoch, produced: produced.clone(), round });
        Ok(produced)
    }

    async fn round(&self, input: &ProduceFacts) -> Result<(Produced, Option<Arc<Round>>), ListError> {
        #[cfg(test)]
        { let fake = lock(&self.test_round).clone(); if let Some(fake) = fake { return fake().await.map(|p| (p, None)); } }
        self.produce_round(input).await
    }

    /// Rodada acordada por arquivo: relê os marcadores e o registro nativo e reclassifica só as
    /// sessões cujo arquivo mudou (e as de `asked`, com a pergunta aberta escrita), sobre a última
    /// produção inteira, sem descoberta nem pergunta ao Python. O retrato passa a levar o resultado.
    pub async fn reclassify(&self, asked: Vec<String>) -> Result<Partial, ListError> {
        let mut slot = self.snapshot.lock().await;
        let epoch = self.epoch.load(Ordering::SeqCst);
        let Some((snap, round)) = slot.as_mut().filter(|s| s.epoch == epoch).and_then(|s| Some((s.produced.clone(), s.round.clone()?))) else {
            return Ok(Partial::NeedsFull);
        };
        let dirs = self.dirs()?;
        let (env, caches, handle) = (self.env.clone(), self.caches.clone(), tokio::runtime::Handle::current());
        let published = self.published.clone();
        let done = tokio::task::spawn_blocking(move || {
            let config_dirs = caches.config_dirs(&dirs);
            let alive = |pid: i64| pid_alive(&*env.procs, pid);
            let io = MuxCapture::new(env.capture_program.clone(), CAPTURE_TIMEOUT, round.inputs.targets.clone());
            let inp = &round.inputs;
            let classified = caches.classify.with(|Classify { classifier, hooks }| {
                let mut sids = hooks.refresh(&config_dirs);
                sids.extend(asked);
                let mut rows: Vec<SessionRow> = round.pre.iter()
                    .filter(|r| r.jsonl.as_deref().and_then(|j| Path::new(j).file_stem()).and_then(|s| s.to_str())
                        .is_some_and(|sid| sids.iter().any(|s| s == sid)))
                    .cloned().collect();
                if rows.is_empty() {
                    return None;
                }
                let facts = Facts { hooks, alive: &alive, config_dirs: &config_dirs, headless: inp.headless.as_ref(),
                    problems: &inp.problems, stall_seconds: inp.facts.stall_seconds, monitors: &published };
                let effects = handle.block_on(classifier.classify_some(&mut rows, &facts, &io));
                Some((rows, effects))
            });
            let (mut rows, effects) = classified?;
            decorate(&env, &caches, &dirs, &config_dirs, inp, &mut rows, io.wall(), io.mono(), false);
            Some((rows, effects))
        }).await.map_err(|e| joined(e, "rodada parcial interrompida"))?;
        self.flush_notes();
        let Some((mut changed, effects)) = done else { return Ok(Partial::Unchanged) };
        crate::session_description::fill_rows(&self.dirs()?.home, &self.env.mux, &mut changed, &self.facts.diag).await;
        crate::dictation::rename_suggestion::fill_rows(&self.dirs()?.home, &self.env.mux, &mut changed).await;
        crate::auto_continue::fill_rows(&self.dirs()?.home, &self.env.mux, &mut changed, &self.facts.diag).await;
        if let Some(service) = self.scheduled.get() { crate::scheduled_tasks::fill_rows(service, &self.dirs()?.home, &self.env.mux, &mut changed).await; }
        let plugins = self.plugin_facts(&changed).await;
        self.project_plugins(&mut changed, &plugins);
        super::subagents_count::fill_partial(&mut changed, &snap.rows, &self.plugin_lives(&plugins));
        super::current_tool::only_working(&mut changed);
        crate::owner_ask::fill_rows(&self.dirs()?.home, &mut changed, &self.facts.diag);
        super::reply::only_free(&mut changed, &super::reply::orq_groups(snap.rows.iter()));
        public_problems(&mut changed);
        list_facts::mark_stale(&mut changed, &snap.facts, snap.facts_ok);
        crate::session_visibility::fill::fill_rows(&self.dirs()?.home, &self.env.mux, &mut changed, &self.facts.diag).await;
        self.gate_problems(&mut changed, false);
        self.demote(effects);
        let mut rows = (*snap.rows).clone();
        for new in changed {
            if let Some(row) = rows.iter_mut().find(|r| r.name == new.name) { *row = new; }
        }
        let produced = Produced { rows: Arc::new(rows), facts: snap.facts, facts_ok: snap.facts_ok };
        if let Some(s) = slot.as_mut() { s.produced = produced.clone(); }
        Ok(Partial::Done(produced))
    }

    /// A produção da lista: descoberta + fatos do Python + classificação + contexto, resposta,
    /// plano, loop e Git. É A função que o hub chama a cada tique; quem quer retrato pede
    /// `snapshot`, que segura a produção em um por vez.
    ///
    /// Linhas Codex, Pi, omp e Kimi levam o estado dos fatos; as de transferência em curso e as
    /// `orq` saem como o Python as deu, sem classificação nem decoração, no fim da lista.
    pub async fn produce(&self, input: &ProduceFacts) -> Result<Produced, ListError> {
        Ok(self.produce_round(input).await?.0)
    }

    async fn other_states(&self, rows: &mut [SessionRow]) -> list_facts::Fetched {
        let mut states = HashMap::new();
        let mut fresh = true;
        let Some(registry) = self.plugin_runtime.get() else {
            for row in rows.iter_mut().filter(|row| list_facts::is_other(&row.provider, row.headless)) {
                row.problema = Some(list_facts::UNAVAILABLE.into());
                fresh = false;
            }
            return list_facts::Fetched { states: Arc::new(states), ok: true, fresh };
        };
        for row in rows.iter_mut().filter(|row| list_facts::is_other(&row.provider, row.headless)) {
            // Adotada ou abrindo já tem quem vigie a vida (o ator e o laço de abertura): adotar só sem dono.
            let mut info = registry.other_info(&row.name).await;
            if info.is_none() {
                if let Some(Err(error)) = registry.ensure_other(&row.name).await {
                    self.facts.diag.report("rust.list_facts_unavailable", &row.name, &error.code, "o ator ainda não comprovou a vida desta sessão");
                }
                info = registry.other_info(&row.name).await;
            }
            if let Some(info) = info {
                row.lifecycle_id = info.lifecycle_id;
                row.jsonl = info.jsonl.map(|path| path.to_string_lossy().into_owned());
                row.tracked = row.jsonl.is_some();
            }
        }
        let snapshots = registry.list_snapshots_readonly().await;
        for row in rows.iter_mut().filter(|row| list_facts::is_other(&row.provider, row.headless)) {
            let read = (|| {
                let key = super::links::runtime_key(row.lifecycle_id.as_deref())?;
                let snapshot = snapshots.get(key)?;
                let generation = snapshot["generation"].as_u64()?;
                if row.lifecycle_id.as_deref() != Some(crate::runtime::other_terminal::lifecycle_id(key, generation).as_str()) { return None; }
                let conversation = row.jsonl.as_deref().map(crate::locate::session_key)?;
                if snapshot["view"]["conversation"].as_str() != Some(conversation.as_str()) { return None; }
                let mut state: list_facts::RowState = serde_json::from_value(snapshot["view"]["public_state"].clone()).ok()?;
                state.last_activity = row.last_activity;
                // Antigravity com terminal: a ferramenta em uso que o ator leu; a decoração decide se entra na linha.
                if row.provider == "antigravity" {
                    row.current_tool = serde_json::from_value(snapshot["view"]["current_tool"].clone()).ok();
                }
                Some((state, super::agy_context::footer_model(&snapshot["view"]["public_state"]["footer_model"])))
            })();
            match read {
                Some((state, footer)) => {
                    if row.provider == "antigravity" { row.model = footer; }
                    states.insert(row.name.clone(), state);
                }
                None => { row.problema = Some(list_facts::UNAVAILABLE.into()); fresh = false; }
            }
        }
        list_facts::Fetched { states: Arc::new(states), ok: true, fresh }
    }

    async fn produce_round(&self, input: &ProduceFacts) -> Result<(Produced, Option<Arc<Round>>), ListError> {
        let dirs = self.dirs()?;
        let (rows, agent_pids, panes, children) = self.discovery(None).await?;
        let mut rows = (*rows).clone();
        let fetched = self.other_states(&mut rows).await;
        let rows = Arc::new(rows);
        // Um ator lento não soma o prazo dele ao dos fatos.
        let runtime = async { match self.runtime.get() { Some(r) => Some(r.snapshots().await), None => None } };
        let (program, kids) = (self.env.capture_program.clone(), children.clone());
        // Os panes desta rodada já dizem quais sessões de atalho existem. Sem nenhuma, com atalho na última
        // lista, só o multiplexador confirma que o último saiu; leitura de panes que descartou linha também
        // não prova ausência.
        let mut seen: Vec<String> = panes.iter().filter(|pane| pane.session.starts_with(local_shortcuts::PREFIX)).map(|pane| pane.session.clone()).collect();
        seen.sort();
        seen.dedup();
        let unproved = { let last = lock(&self.local); last.panes_partial || (seen.is_empty() && last.shortcuts.as_deref().is_some_and(|list| list != "[]")) };
        let sessions = (!unproved).then_some(seen);
        let shortcuts = self.shortcuts.round(move || async move { local_shortcuts::list_all(&program, &kids, sessions).await });
        let (runtime, plugins) = tokio::join!(runtime, self.plugin_facts(&rows));
        let (facts_ok, facts_fresh) = (fetched.ok, fetched.fresh);
        let states = fetched.states;
        let facts = Arc::new(self.local_facts(&rows, &dirs, states, shortcuts).await?);
        let (mut rows, mut aside) = list_facts::apply(Arc::unwrap_or_clone(rows), &facts, facts_ok);
        if let Some(share) = self.shares.get() {
            let active = share.store.active_sessions();
            list_facts::mark_shared(&mut rows, &active);
            list_facts::mark_shared(&mut aside, &active);
            super::pair_levels::mark_pair_levels(rows.iter_mut().chain(aside.iter_mut()), share);
        }
        let mut targets = pane_targets(&panes, &agent_pids, &children);
        if let Some(registry) = self.plugin_runtime.get() {
            let handoffs = registry.handoff_views();
            if !handoffs.is_empty() {
                for row in rows.iter_mut().chain(aside.iter_mut()) { row.handoff = handoffs.get(&row.name).cloned(); }
            }
            for row in rows.iter_mut().filter(|row| row.provider == "claude") {
                if let Some(Ok(reading)) = plugins.get(&row.name) {
                    row.lifecycle_id = super::links::session_life(Some(&reading.binding.key), None);
                    match registry.terminal_target(&row.name).await {
                        Ok(Some(target)) if target.key == reading.binding.key && target.generation == reading.binding.generation
                            && target.binding.conversation == reading.binding.conversation => {
                            row.jsonl = Some(target.transcript.to_string_lossy().into_owned());
                            targets.insert(row.name.clone(), target.binding.pane);
                        }
                        Err(error) => row.problema = Some(error.code),
                        Ok(Some(_)) => row.problema = Some("erro_interacao_desatualizada".into()),
                        _ => {},
                    }
                }
            }
        }
        let terminal = match self.plugin_runtime.get() { Some(registry) => registry.terminal_problems().await, None => BTreeMap::new() };
        let problems = claude_problems(&rows, &facts.problems, &terminal);
        // Os caminhos saem das entradas abertas, sem pedir ao ator: um ocupado não atrasa a lista.
        let queue_files = match self.plugin_runtime.get() { Some(registry) => registry.queue_files().await, None => Default::default() };
        let (env, caches) = (self.env.clone(), self.caches.clone());
        let inputs = Arc::new(RoundInputs { targets: Arc::new(targets),
            headless: runtime.map(|by_key| headless_by_name(&rows, by_key)), facts: facts.clone(), agent_pids, problems });
        // Só o hub acorda por arquivo: sem lista do dono aberta, ninguém usaria a cópia.
        let keep = input.owner_clients > 0;
        let handle = tokio::runtime::Handle::current();
        // Teto dos caches por sessão acompanha as linhas vivas: acima dele cada tique relia do zero.
        capped::set_live(rows.len() + aside.len());
        // Classificação e decoração leem arquivo (marcador, transcript, plano) e esperam captura:
        // fora da thread do runtime, que atende todas as conexões.
        let (inp, published) = (inputs.clone(), self.published.clone());
        let (round_panes, round_children) = (panes.clone(), children.clone());
        let (rows, effects, git_dirs, pre) = tokio::task::spawn_blocking(move || {
            let config_dirs = caches.config_dirs(&dirs);
            let alive = |pid: i64| pid_alive(&*env.procs, pid);
            let io = MuxCapture::new(env.capture_program.clone(), CAPTURE_TIMEOUT, inp.targets.clone());
            // Antes do `pre`: a rodada parcial reclassifica a partir dele e não pode perder as portas.
            super::ports::fill(&mut rows, &round_panes, &inp.agent_pids, &round_children, &dirs);
            caches.queue.fill(&mut rows, &queue_files);
            let pre: Vec<SessionRow> = if keep { rows.iter().filter(|r| r.provider == "claude").cloned().collect() } else { Vec::new() };
            let (stall, wall) = (inp.facts.stall_seconds, io.wall());
            for row in rows.iter_mut().filter(|r| r.provider == "codex") {
                // Codex abrindo, ainda sem thread: os passos e o menu só estão na tela.
                if !row.headless && row.jsonl.is_none() && let Ok(pane) = handle.block_on(io.capture(&row.name)) {
                    local_facts::codex_launch(row, &pane);
                }
                local_facts::codex_row(row, stall, wall);
            }
            let codex: HashSet<String> = rows.iter().filter(|r| r.provider == "codex").map(|r| r.name.clone()).collect();
            local_facts::forget_codex_status(&|name| codex.contains(name));
            let effects = caches.classify.with(|Classify { classifier, hooks }| {
                hooks.refresh(&config_dirs);
                let facts = Facts { hooks, alive: &alive, config_dirs: &config_dirs,
                    headless: inp.headless.as_ref(), problems: &inp.problems, stall_seconds: inp.facts.stall_seconds,
                    monitors: &published };
                handle.block_on(classifier.classify(&mut rows, &facts, &io))
            });
            // Travada pelo estado que a classificação decidiu (o do ator).
            for row in rows.iter_mut().filter(|r| r.provider == "codex") {
                row.stalled = row.state == "working" && row.last_activity.is_some_and(|l| wall - l > stall);
            }
            let git_dirs = decorate(&env, &caches, &dirs, &config_dirs, &inp, &mut rows, io.wall(), io.mono(), true);
            (rows, effects, git_dirs, pre)
        }).await.map_err(|e| joined(e, "produção interrompida"))?;
        self.flush_notes();
        self.refresh_git(git_dirs);
        self.demote(effects);
        let mut rows = rows;
        crate::session_description::fill_rows(&self.dirs()?.home, &self.env.mux, &mut rows, &self.facts.diag).await;
        crate::dictation::rename_suggestion::fill_rows(&self.dirs()?.home, &self.env.mux, &mut rows).await;
        crate::auto_continue::fill_rows(&self.dirs()?.home, &self.env.mux, &mut rows, &self.facts.diag).await;
        if let Some(service) = self.scheduled.get() { crate::scheduled_tasks::fill_rows(service, &self.dirs()?.home, &self.env.mux, &mut rows).await; }
        self.project_plugins(&mut rows, &plugins);
        super::subagents_count::fill(&mut rows, inputs.headless.as_ref(), &self.plugin_lives(&plugins));
        super::current_tool::only_working(&mut rows);
        public_problems(&mut rows);
        rows.extend(aside);
        // Com a lista inteira: as linhas `orq` vêm em `aside`.
        let orq = super::reply::orq_groups(rows.iter());
        crate::owner_ask::fill_rows(&self.dirs()?.home, &mut rows, &self.facts.diag);
        super::reply::only_free(&mut rows, &orq);
        list_facts::mark_stale(&mut rows, &facts, facts_ok);
        crate::session_visibility::fill::fill_rows(&self.dirs()?.home, &self.env.mux, &mut rows, &self.facts.diag).await;
        self.gate_problems(&mut rows, true);
        self.prune_gone(&rows, Instant::now());
        self.record_live(&rows, facts_fresh && !facts.unknown);
        let round = keep.then(|| Arc::new(Round { inputs, pre }));
        Ok((Produced { rows: Arc::new(rows), facts, facts_ok }, round))
    }

    /// Os fatos que o Python dava sobre todas as linhas, lidos do disco: transferências, orquestrações,
    /// acesso de convidado, problema do Claude sem terminal, prazo da travada e atalhos. Leitura que
    /// falha fica com a última boa e vai ao diário; registro de transferência ilegível tira só ele.
    async fn local_facts(&self, rows: &Arc<Vec<SessionRow>>, dirs: &Dirs, states: list_facts::States,
        shortcuts: Option<Result<String, &'static str>>) -> Result<ListFacts, ListError> {
        let (found, d) = (rows.clone(), dirs.clone());
        let (transfers, (orq, orq_failed), guests, problems, stall_seconds) = tokio::task::spawn_blocking(move || {
            let problems: BTreeMap<String, String> = found.iter().filter(|r| r.provider == "claude" && r.headless)
                .filter_map(|r| Some((r.name.clone(), local_facts::headless_problem(&d.home, &r.name)?))).collect();
            (local_transfers::transfers(&found, &d), local_facts::orq_rows(&d.home, wall_now()),
                local_facts::Guests::read(&d.claude), problems, local_facts::stall_seconds(&d.claude))
        }).await.map_err(|e| joined(e, "fatos locais interrompidos"))?;
        if let Some(why) = orq_failed {
            self.facts.diag.report_with("rust.list_orq_unavailable", "", "list_orq_unavailable", "orquestração ilegível; fica a última linha boa",
                serde_json::json!({"detalhe": why}));
        }
        let (unknown, transfers, shortcuts) = {
            let mut last = lock(&self.local);
            match transfers {
                Ok(mut now) => {
                    let before = last.transfers.take().unwrap_or_default();
                    now.keep_last(&before, rows);
                    // Uma linha por registro que mudou de situação, não uma por rodada.
                    for skipped in now.skipped.iter().filter(|skipped| !before.skipped.contains(skipped)) {
                        self.facts.diag.report_episode("rust.list_transfer_skipped", skipped.session.as_deref().unwrap_or_default(), &skipped.code,
                            "registro de transferência ilegível ficou de fora; o resto da lista segue", serde_json::json!({"registro": skipped.item}), false);
                    }
                    last.transfers = Some(now);
                }
                Err(code) => self.facts.diag.report("rust.list_transfers_unavailable", "", &code, "transferências ilegíveis; fica a última leitura boa"),
            }
            match shortcuts {
                None => {}
                Some(Ok(s)) => last.shortcuts = Some(s),
                Some(Err(code)) => self.facts.diag.report("rust.list_shortcuts_unavailable", "", code, "terminais de atalho sem resposta; fica a última leitura"),
            }
            (last.transfers.is_none(), last.transfers.clone().unwrap_or_default(), last.shortcuts.clone())
        };
        let transfer_problems = transfers.skipped.into_iter().filter_map(|skipped| skipped.session).collect();
        let (overrides, frozen) = (transfers.rows, transfers.frozen);
        let mut names: Vec<(String, Option<String>)> = Vec::new();
        if guests.has_claims() {
            let all: HashSet<&str> = rows.iter().chain(&overrides).chain(&orq).map(|r| r.name.as_str()).collect();
            for name in all {
                let life = match (guests.claimed(name), self.shares.get()) {
                    (true, Some(share)) => share.lives.life(name, false).await,
                    _ => None,
                };
                names.push((name.to_owned(), life));
            }
        }
        let (owners, hidden) = tokio::task::spawn_blocking(move || guests.access(&names))
            .await.map_err(|e| joined(e, "acesso de convidados interrompido"))?;
        Ok(ListFacts { states, overrides, frozen, orq, owners, hidden: hidden.into_iter().collect(), problems, stall_seconds,
            shortcuts, transfer_problems, unknown })
    }

    /// Git em segundo plano, um por pasta: um repositório lento não atrasa o card de ninguém. Só
    /// as pastas que `git_due` escolheu; `git::summary` ainda guarda o resultado por 3 s.
    fn refresh_git(&self, dirs: Vec<GitDue>) {
        for GitDue { dir } in dirs {
            if !lock(&self.git_running).insert(dir.clone()) {
                continue;
            }
            let (caches, running, slots) = (self.caches.clone(), self.git_running.clone(), self.git_slots.clone());
            let diag = self.facts.diag.clone();
            tokio::spawn(async move {
                let Ok(_permit) = slots.acquire_owned().await else {
                    lock(&running).remove(&dir);
                    return;
                };
                let key = dir.clone();
                let done = tokio::task::spawn_blocking(move || {
                    // A pasta só chega aqui com refs/índice mudados ou pelo teto: o resumo guardado por 3 s é o de antes.
                    hangar_workspace::git::invalidate(Path::new(&dir));
                    let summary = hangar_workspace::git::summary(Some(&dir), false);
                    // Repositório limpo dispensa o `git diff --numstat HEAD` extra a cada rodada.
                    let diff = if summary.is_object() && summary["dirty"].as_u64() == Some(0) {
                        serde_json::json!({"added": 0, "removed": 0})
                    } else {
                        hangar_workspace::git::summary(Some(&dir), true)
                    };
                    // Sem `.git` o nulo é "não é repositório"; com ele, a consulta falhou.
                    let failed = (summary.is_null() || diff.is_null()) && Path::new(&dir).join(".git").exists();
                    let mut git = lock(&caches.git);
                    let before = git.remove(&dir).unwrap_or_default();
                    // Consulta que falhou fica com o último número bom, que segue o melhor valor.
                    let keep = |new: Value, old: Value| if new.is_null() { old } else { new };
                    git.insert(dir.clone(), (keep(summary, before.0), keep(diff, before.1)));
                    drop(git);
                    // Versão lida depois do `git status`, que pode regravar o índice. Consulta que falhou não
                    // grava a versão: a próxima rodada tenta de novo, sem esperar o teto.
                    if !failed {
                        lock(&caches.git_gate).insert(dir.clone(), GitGate { at: Instant::now(), fingerprint: git_fingerprint(&dir) });
                    }
                    failed
                }).await;
                // A pasta no diário pelo nome, sem o caminho inteiro.
                let repo = Path::new(&key).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match done {
                    Ok(false) => {}
                    Ok(true) => diag.report("rust.list_git_stale", &repo, "list_git_stale", "git da pasta falhou; fica o último número"),
                    Err(_) => diag.report("rust.list_git_stale", &repo, "list_git_failed", "resumo de Git interrompido; fica o último número"),
                }
                // Mesmo depois de um pânico: senão a pasta nunca mais teria Git.
                lock(&running).remove(&key);
            });
        }
    }

    /// Falhas vistas pela leitura síncrona da rodada, ao diário.
    fn flush_notes(&self) {
        for n in list_facts::take_notes() {
            self.facts.diag.report_with(n.event, &n.session, &n.code, n.reason, n.fields);
        }
        let hits = std::mem::take(&mut *self.caches.limits.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for hit in hits {
            tracing::info!(session = %hit.name, window = %hit.limit.window, "lista: aviso de limite de uso no fim do transcript");
            self.facts.diag.report("rust.list_limit_seen", &hit.name, &format!("limit_seen:{}", hit.limit.window), "a lista viu o aviso de limite de uso e o entregou ao vigia da troca de conta");
            match self.plugin_runtime.get() {
                Some(runtime) => { runtime.usage_limit(hit); }
                None => self.facts.diag.report("rust.list_limit_seen", &hit.name, "limit_no_runtime", "a lista viu o aviso de limite sem o runtime para entregá-lo"),
            }
        }
        let refusals = std::mem::take(&mut *self.caches.refusals.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for hit in refusals {
            match self.plugin_runtime.get() {
                Some(runtime) => runtime.auth_failed(&hit.name, hit.account.map(PathBuf::from), &hit.code),
                None => self.facts.diag.report("rust.list_limit_seen", &hit.name, "auth_no_runtime", "a lista viu a recusa do login sem o runtime para entregá-la"),
            }
        }
        let stops = std::mem::take(&mut *self.caches.stops.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for hit in stops {
            match self.plugin_runtime.get() {
                Some(runtime) => runtime.turn_stopped(hit),
                // O fim normal é a maioria: só a parada passageira perdida vai ao diário.
                None if hit.kind.is_transient() => self.facts.diag.report("rust.list_limit_seen", &hit.name, "stop_no_runtime", "a lista viu a parada passageira sem o runtime para entregá-la"),
                None => {}
            }
        }
    }

    /// Sessão fora da lista há `FORGET_AFTER` sai dos caches por nome, como o `_forget` do fechamento:
    /// quem morreu sem o Python fechar (tmux morto por fora) não ocupa o cache até o teto. O prazo
    /// cobre a linha que some numa rodada só (pane ilegível) sem perder a resolução semeada.
    fn prune_gone(&self, rows: &[SessionRow], now: Instant) {
        let mut seen = lock(&self.seen);
        for row in rows {
            seen.insert(row.name.clone(), now);
        }
        let expired: Vec<String> = seen.iter().filter(|(_, at)| now.duration_since(**at) >= FORGET_AFTER).map(|(n, _)| n.clone()).collect();
        for name in expired {
            seen.remove(&name);
            self.forget(&name);
        }
    }

    /// Fatos que falharam ou sessão que publica página (Claude, Codex) sem transcript: não dá
    /// para dizer quem morreu. Pi, omp e Kimi não publicam e não travam a limpeza.
    fn record_live(&self, rows: &[SessionRow], facts_ok: bool) {
        let unknown = rows.iter().any(|r| r.jsonl.is_none() && matches!(r.provider.as_str(), "claude" | "codex"));
        let live = (facts_ok && !unknown).then(|| (Instant::now(), rows.iter().filter_map(|r| r.jsonl.clone()).collect()));
        *lock(&self.live_jsonl) = live;
    }

    /// Transcripts vivos pela última rodada do dono. Rodada velha também é `None`: com a lista
    /// fechada, sessão criada depois dela pareceria morta.
    pub fn live_jsonl(&self) -> Option<HashSet<String>> {
        lock(&self.live_jsonl).as_ref().filter(|(at, _)| at.elapsed() < LIVE_FRESH).map(|(_, set)| set.clone())
    }

    /// Não espera a rodada em curso: entra na fila e vale antes da próxima leitura do cache.
    pub fn seed(&self, name: &str, jsonl: &str) {
        let (name, jsonl) = (name.to_owned(), jsonl.to_owned());
        self.caches.resolver.apply(move |r| r.seed(&name, &jsonl));
    }

    /// `_forget`: nome reusado por outra sessão não herda nada da morta. Não espera, como `seed`.
    pub fn forget(&self, name: &str) {
        self.nav.forget(name);
        lock(&self.plugin_projection).remove(name);
        lock(&self.problems).remove(name);
        crate::dictation::rename_suggestion::forget_pane_key(name);
        let c = &self.caches;
        let n = name.to_owned();
        c.resolver.apply({ let n = n.clone(); move |r| r.forget(&n) });
        c.decor.apply({
            let n = n.clone();
            move |d| {
                d.context.forget(&n);
                d.agy.forget(&n);
                d.replies.forget(&n);
                d.tools.forget(&n);
            }
        });
        c.classify.apply(move |k| k.classifier.forget(&n));
    }

    /// Não espera, como `seed`.
    pub fn rename(&self, old: &str, new: &str) {
        self.nav.rename(old, new);
        // O loop e o `then` vão com o nome, e quem encadeava para o velho passa a apontar o novo.
        if let Ok(dirs) = self.dirs() && let Err(error) = crate::loops::store::Store::new(&dirs.claude).rename(old, new) {
            self.facts.diag.report("loop.rename_failed", new, &format!("{:?}", error.kind()), "loop ou then não acompanhou a troca de nome");
        }
        let mut projected = lock(&self.plugin_projection);
        projected.remove(old); projected.remove(new);
        drop(projected);
        let c = &self.caches;
        let (o, n) = (old.to_owned(), new.to_owned());
        c.resolver.apply({ let (o, n) = (o.clone(), n.clone()); move |r| r.rename(&o, &n) });
        c.decor.apply({ let (o, n) = (o.clone(), n.clone()); move |d| { d.context.forget(&o); d.replies.rename(&o, &n); } });
        c.classify.apply(move |k| k.classifier.rename(&o, &n));
    }
}

impl Caches {
    /// Pastas de conta (`list_config_dirs` + a base do backend): `CP_CLAUDE_CONFIG_DIRS` ou
    /// `~/.claude*`. Sobrar pasta só custa um `read_dir` vazio; faltar some com o marcador.
    fn config_dirs(&self, dirs: &Dirs) -> Arc<Vec<PathBuf>> {
        if let Some((at, v)) = &*lock(&self.config_dirs) && at.elapsed() < CONFIG_DIRS_TTL {
            return v.clone();
        }
        let mut found: Vec<PathBuf> = match std::env::var("CP_CLAUDE_CONFIG_DIRS").ok().filter(|s| !s.trim().is_empty()) {
            Some(raw) => raw.split(',').map(str::trim).filter(|s| !s.is_empty())
                .map(|item| expand_home(&labelled_path(item), &dirs.home)).collect(),
            None => match std::fs::read_dir(&dirs.home) {
                Ok(entries) => entries.flatten()
                    .filter(|e| account_dir_name(&e.file_name().to_string_lossy()) && e.path().is_dir())
                    .map(|e| e.path()).collect(),
                Err(e) => {
                    // Sem as outras contas os marcadores delas somem: avisa e não guarda, tenta de novo no tique.
                    if crate::warn_limit::allow(None, "list_config_dirs_unreadable") {
                        tracing::warn!(code = "list_config_dirs_unreadable", kind = ?e.kind(), "pastas de conta ilegíveis");
                    }
                    return Arc::new(vec![dirs.claude.clone()]);
                }
            },
        };
        found.push(dirs.claude.clone());
        let mut seen = std::collections::HashSet::new();
        found.retain(|p| seen.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())));
        let v = Arc::new(found);
        *lock(&self.config_dirs) = Some((Instant::now(), v.clone()));
        v
    }
}

/// `~/.claude*` sem as travas do Claude Code (`~/.claude.json.lock`, `~/.claude-x.lock`): quem usa
/// esta lista grava estado nas pastas, e a trava que ganha arquivo nunca mais é removida.
fn account_dir_name(name: &str) -> bool {
    name.starts_with(".claude") && !name.ends_with(".lock")
}

pub(crate) fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => home.join(rest),
        None if path == "~" => home.to_owned(),
        None => PathBuf::from(path),
    }
}

/// `rótulo:caminho` ou só o caminho; letra única seguida de barra é drive do Windows.
fn labelled_path(item: &str) -> String {
    match item.split_once(':') {
        Some((label, path)) if !(cfg!(windows) && label.len() == 1 && path.starts_with(['\\', '/'])) => path.trim().to_owned(),
        _ => item.to_owned(),
    }
}

/// (código, chave, motivo) de um arquivo ou processo que a descoberta não leu: vai ao diário.
/// Linhas descobertas, o pid do agente de cada uma (contexto de abertura e alvo da captura) e o que
/// a descoberta não conseguiu ler.
fn run_discovery(panes: &[Pane], procs: &dyn ProcessView, children: &ChildrenMap, resolver: &mut Resolver, dirs: &Dirs)
    -> (Vec<SessionRow>, HashMap<String, u32>, Vec<discover::DiscoveryProblem>) {
    let found = discover_other::discover_rows(panes, procs, children, resolver, dirs);
    (found.rows, found.agent_pids, found.problems)
}

/// Retrato do runtime (por chave) no nome de cada linha Claude sem terminal e de cada linha Codex: a
/// linha leva a chave na vida (`k:<chave>`). Linha sem chave fica fora, como sessão parada. Codex com
/// terminal só entra quando o Rust tem o ator dela: quem publica é o dono, não a presença do pane.
/// Falha ao identificar a pergunta de uma linha Claude (sidecar, plugin, vínculo do Rust): a tela recebe um
/// código só, com frase; o código interno vai ao diário da lista.
pub(crate) const INTERACTION_UNAVAILABLE: &str = "interacao_indisponivel";
impl ListBridge {
    /// Linha com problema que ainda não valeu pelo prazo sai sem ele. `complete`: rodada com todas as
    /// linhas; o portão de quem sumiu da lista vai embora.
    fn gate_problems(&self, rows: &mut [SessionRow], complete: bool) {
        use crate::problem_gate::Gate;
        let hold = Duration::from_millis(self.problem_hold_ms.load(std::sync::atomic::Ordering::Relaxed));
        let now = tokio::time::Instant::now().into_std();
        let mut gates = lock(&self.problems);
        if complete {
            gates.retain(|name, _| rows.iter().any(|row| &row.name == name));
            self.shown.retain(|name| rows.iter().any(|row| row.name == name));
        }
        for row in rows.iter_mut() {
            // Diagnóstico sai já, sem prazo: o código fica no diário da lista, nunca na tela nem no `Shown`.
            if let Some(code) = row.problema.as_deref().filter(|code| crate::problem_gate::diagnostic(code, &row.state)) {
                // A linha não traz o detalhe do problema: vão o estado e o tipo da sessão, que situam o código.
                list_facts::note_with("rust.problem_hidden", &row.name, code.to_owned(), "aviso de diagnóstico fora da tela",
                    serde_json::json!({"via": "lista", "estado": &row.state, "provider": &row.provider, "sem_terminal": if row.headless { 1 } else { 0 }}));
                // A lista não tem o detalhe: a causa sai `other`, num registro separado do que a conversa grava com causa.
                if let Some((code, cause)) = crate::problem_gate::health(code, None)
                    && crate::warn_limit::allow(Some(&row.name), &format!("health_list:{code}")) {
                    crate::telemetry_hooks::report_health(code, cause, hangar_usage_diary::Severity::Warn, Some(&row.name), Vec::new(), None);
                }
                row.problema = None;
            }
            let gate = gates.entry(row.name.clone()).or_default().admit(row.problema.as_deref(), now, hold);
            if matches!(gate, Gate::Hold(_)) { row.problema = None; }
            self.shown.set(&row.name, row.problema.as_deref());
        }
    }

    /// O que a lista mostra de cada sessão, para o hub da conversa nascer igual.
    pub fn shown_problems(&self) -> Arc<crate::problem_gate::Shown> { self.shown.clone() }

    /// Prazo do portão de problemas da lista; os testes dos produtores o zeram.
    pub fn set_problem_hold(&self, hold: Duration) { self.problem_hold_ms.store(hold.as_millis() as u64, std::sync::atomic::Ordering::Relaxed); }

    /// Intervalo do tique da lista; permite aos testes provar acordar por arquivo sem depender de relógio real.
    pub fn set_tick(&self, tick: Duration) { self.tick_ms.store(tick.as_millis() as u64, std::sync::atomic::Ordering::Relaxed); }

    pub(crate) fn tick(&self) -> Duration { Duration::from_millis(self.tick_ms.load(std::sync::atomic::Ordering::Relaxed)) }

    pub fn owner_clients_count(&self) -> u32 { self.owner_clients.load(std::sync::atomic::Ordering::Relaxed) }
}

/// O erro do plugin entra na linha só no lugar de nada ou de diagnóstico: a mensagem presa (código de tela)
/// não pode ser tapada por um código que o portão depois esconde.
fn set_unless_screen(row: &mut SessionRow, code: String) {
    if row.problema.as_deref().is_none_or(crate::problem_gate::is_diagnostic) { row.problema = Some(code); }
    else { list_facts::note("rust.problem_hidden", &row.name, code, "erro do plugin atrás do aviso de tela"); }
}

/// Causa interna de não identificar a pergunta aberta: a tela recebe `interacao_indisponivel` (lista e conversa).
pub(crate) fn interaction_unidentified(code: &str) -> bool {
    code.starts_with("askq_") || code.starts_with("erro_interacao_") || (code.starts_with("plugin_") && code.ends_with("_invalid"))
        || matches!(code, "runtime_binding" | "list_plugin_source_absent" | "terminal_target_missing" | "terminal_capture_target_changed" | "plugin_store_unavailable")
}

fn public_problems(rows: &mut [SessionRow]) {
    for row in rows.iter_mut().filter(|row| row.provider == "claude") {
        let Some(code) = row.problema.as_deref() else { continue };
        if interaction_unidentified(code) {
            list_facts::note("rust.list_interaction_unavailable", &row.name, code.to_owned(), "lista: pergunta da sessão sem identidade");
            row.problema = Some(INTERACTION_UNAVAILABLE.into());
        }
    }
}

/// Problema do runtime das linhas Claude: sem terminal, o gravado no sidecar; com terminal, o do ator do Rust.
fn claude_problems(rows: &[SessionRow], headless: &BTreeMap<String, String>, terminal: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut problems = headless.clone();
    for row in rows.iter().filter(|row| row.provider == "claude" && !row.headless) {
        match terminal.get(&row.name) {
            Some(code) => { problems.insert(row.name.clone(), code.clone()); }
            None => { problems.remove(&row.name); }
        }
    }
    problems
}

/// Linha cuja vista vem do retrato do runtime: a sem terminal e todo Codex e OpenCode (com terminal o ator é o mesmo).
pub(super) fn from_runtime(row: &SessionRow) -> bool {
    matches!(row.provider.as_str(), "codex" | "opencode") || (row.headless && matches!(row.provider.as_str(), "claude" | "antigravity"))
}

fn headless_by_name(rows: &[SessionRow], by_key: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    let mut by_key = by_key;
    rows.iter().filter(|r| from_runtime(r)).filter_map(|r| {
        let key = r.lifecycle_id.as_deref()?.strip_prefix("k:")?;
        Some((r.name.clone(), by_key.remove(key)?))
    }).collect()
}

/// Alvo da captura de cada sessão: o pane do agente; sem como saber, `=<sessão>:` (o ativo).
fn pane_targets(panes: &[Pane], agent_pids: &HashMap<String, u32>, children: &ChildrenMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pane in panes {
        let mine = panes.iter().filter(|p| p.session == pane.session).count() == 1
            || agent_pids.get(&pane.session).is_some_and(|a| pane.pid.is_some_and(|p| descends(i64::from(*a), i64::from(p), children)));
        if let (true, Some(t)) = (mine, pane.target()) {
            out.insert(pane.session.clone(), t);
        }
    }
    out
}

/// `pid` é `root` ou descende dele no mapa de processos?
pub(crate) fn descends(pid: i64, root: i64, children: &ChildrenMap) -> bool {
    let mut stack = vec![root];
    let mut seen = std::collections::HashSet::new();
    while let Some(p) = stack.pop() {
        if p == pid {
            return true;
        }
        if seen.insert(p) {
            stack.extend(children.get(&p).into_iter().flatten());
        }
    }
    false
}

pub(crate) fn pid_alive(procs: &dyn ProcessView, pid: i64) -> bool { pid > 0 && procs.start_time(pid).is_some() }

fn git_dir(row: &SessionRow) -> &str { row.git_cwd.as_deref().or(row.cwd.as_deref()).unwrap_or("") }

fn apply_git(row: &mut SessionRow, summary: &Value, diff: &Value) {
    let n = |v: &Value, k: &str| v[k].as_u64().and_then(|x| u32::try_from(x).ok());
    if !summary.is_null() {
        (row.git_dirty, row.git_ahead, row.git_behind) = (n(summary, "dirty"), n(summary, "ahead"), n(summary, "behind"));
    }
    if !diff.is_null() {
        (row.git_added, row.git_removed) = (n(diff, "added"), n(diff, "removed"));
    }
}

/// Contexto, resposta, plano, loop e Git das linhas classificadas; devolve as pastas com Git.
/// `whole`: a rodada inteira, que também tira do cache de Git as pastas sem sessão (a parcial só
/// tem as linhas que reclassificou).
#[allow(clippy::too_many_arguments)]
fn decorate(env: &ListEnv, caches: &Caches, dirs: &Dirs, config_dirs: &[PathBuf], inp: &RoundInputs,
            rows: &mut [SessionRow], wall: f64, mono: f64, whole: bool) -> Vec<GitDue> {
    let mut accounts = crate::accounts::environment::AccountEnvironment::capture();
    accounts.home = dirs.home.clone();
    accounts.claude_base = dirs.claude.clone();
    for row in rows.iter_mut().filter(|row| row.engine.is_none()) {
        if row.provider == "kimi" {
            row.conta = crate::provider_accounts::kimi_account(&accounts);
        } else if matches!(row.provider.as_str(), "pi" | "omp") {
            let config = inp.agent_pids.get(&row.name)
                .and_then(|pid| env.procs.env_var(i64::from(*pid), "CLAUDE_CONFIG_DIR").ok().flatten())
                .map(PathBuf::from).unwrap_or_else(|| dirs.claude.clone());
            let provider = row.jsonl.as_deref().and_then(|jsonl| crate::provider_models::pi_provider(jsonl, &config));
            row.conta = crate::provider_accounts::pi_account(&accounts, provider.as_deref());
        }
    }
    caches.decor.with(|d| {
        for row in rows.iter_mut().filter(|r| r.provider == "claude") {
            let pid = inp.agent_pids.get(&row.name).map(|p| i64::from(*p));
            decorate_context(&mut d.context, row, pid, &*env.procs, dirs, config_dirs, wall, mono);
        }
        let pricing = crate::costs::pricing::default_dir();
        for row in rows.iter_mut().filter(|r| r.provider == "antigravity") {
            let live = inp.headless.as_ref().and_then(|views| views.get(&row.name)).map(|snapshot| &snapshot["view"]);
            d.agy.decorate(row, &pricing, live);
        }
        for row in rows.iter_mut().filter(|r| r.provider == "opencode") {
            let live = inp.headless.as_ref().and_then(|views| views.get(&row.name)).map(|snapshot| &snapshot["view"]);
            row.context = live.and_then(super::agy_context::live_usage);
            row.cost_usd = live.and_then(|view| view["cost"].as_f64());
            row.usage_windows = live.map(|view| live_windows(view, wall)).unwrap_or_default();
        }
        // O fim do transcript já gravado: o aviso de limite do Claude com terminal vai ao vigia daqui.
        // Antes das respostas: o vigia relê pelo mtime, e elas trocam `last_activity` pela hora da conversa.
        for row in rows.iter() {
            let started = inp.agent_pids.get(&row.name).and_then(|pid| env.procs.start_time(i64::from(*pid)));
            if let Some(limit) = d.limits.seen(row, started, wall) {
                let account = super::context::config_dir_of(row.conta.as_deref()).unwrap_or_else(|| dirs.claude.clone());
                caches.limits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(crate::runtime::gateway::LimitHit {
                    name: row.name.clone(), provider: "claude".into(), account: Some(account.to_string_lossy().into_owned()), limit });
            }
            if let Some(code) = d.refusals.seen_auth(row, started) {
                let account = super::context::config_dir_of(row.conta.as_deref()).unwrap_or_else(|| dirs.claude.clone());
                caches.refusals.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(crate::runtime::gateway::AuthHit {
                    name: row.name.clone(), account: Some(account.to_string_lossy().into_owned()), code });
            }
            if let Some(hit) = d.stops.seen_stop(row, started) {
                caches.stops.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(hit);
            }
        }
        for (name, error) in d.replies.decorate(rows, |_| None) {
            if crate::warn_limit::allow(Some(&name), "list_reply_unreadable") {
                tracing::warn!(session = %name, kind = ?error.kind(), "lista: última resposta ilegível");
            }
            list_facts::note("rust.list_reply_unreadable", &name, format!("{:?}", error.kind()), "última resposta ilegível");
        }
        d.tools.fill(rows, inp.headless.as_ref(), whole);
    });
    caches.costs.fill(rows, whole);
    caches.efforts.fill(rows, whole, &inp.agent_pids, &*env.procs, config_dirs, wall, inp.headless.as_ref());
    caches.plans.with(|plans| rows.iter_mut().for_each(|row| plans.decorate(row, wall, mono)));
    for row in rows.iter_mut() {
        if let Some(p) = super::links::fill_loop(row, dirs) {
            list_facts::note("rust.list_discovery", &p.key, p.code.to_owned(), p.reason);
        }
    }
    let mut git = lock(&caches.git);
    for row in rows.iter_mut() {
        let (summary, diff) = git.get(git_dir(row)).cloned().unwrap_or_default();
        apply_git(row, &summary, &diff);
    }
    if !whole {
        return Vec::new();
    }
    // Pasta sem sessão sai: o cache não cresce com cada repositório que já passou pela lista.
    let live: HashSet<&str> = rows.iter().map(git_dir).filter(|d| !d.is_empty()).collect();
    git.retain(|d, _| live.contains(d.as_str()));
    drop(git);
    git_due_dirs(caches, rows, Instant::now())
}

/// `_claude_reading` com o cache de 20 s por (nome, transcript).
#[allow(clippy::too_many_arguments)]
fn decorate_context(cache: &mut ContextCache, row: &mut SessionRow, pid: Option<i64>, procs: &dyn ProcessView,
                    dirs: &Dirs, config_dirs: &[PathBuf], wall: f64, mono: f64) {
    let Some(jsonl) = row.jsonl.clone() else { return };
    let (ctx, model) = if cache.stale(&row.name, &jsonl, mono) {
        let version = context::source_version(&jsonl);
        let stem = Path::new(&jsonl).file_stem().and_then(|s| s.to_str()).map(str::to_owned);
        let chosen = super::choices::sidecar(&super::choices::Inputs {
            conversation: stem.as_deref(), config_dirs, now: wall, ..Default::default() }).and_then(|p| p.model);
        let (opened, declared) = if row.headless {
            let meta = headless_meta(&dirs.home.join(".hangar/claude-headless").join(format!("{}.json", row.name)), &row.name);
            (meta["model"].as_str().map(str::to_owned), context::declared_window_value(&meta["context_window"]))
        } else if let Some(pid) = pid {
            let declared = procs.env_var(pid, "CLAUDE_CODE_MAX_CONTEXT_TOKENS").ok().flatten()
                .and_then(|v| context::declared_window(&v.to_string_lossy()));
            (context::opened_model(&procs.argv(pid)), declared)
        } else {
            (None, None)
        };
        let account_dir = context::config_dir_of(row.conta.as_deref()).unwrap_or_else(|| dirs.claude.clone());
        let version = version.with_settings(&account_dir);
        let scan = cache.scan(&row.name, &jsonl, &version);
        cache.keep_windows_at(dirs.home.join(".hangar/context-windows.json"));
        let reading = cache.reading(&ReadingInputs { jsonl: Path::new(&jsonl), account_dir: &account_dir, cwd: row.cwd.as_deref().map(Path::new),
            chosen: chosen.as_deref(), opened: opened.as_deref(), declared, engine: row.engine.is_some() }, &scan,
            row.headless);
        cache.store_with(&row.name, &jsonl, mono, reading, version, Some(scan))
    } else {
        cache.cached(&row.name, &jsonl)
    };
    (row.context, row.model) = (ctx, model);
}

/// Sidecar da sessão sem terminal: ilegível ou torto avisa, senão o modelo e a janela caem calados
/// nos da conta.
fn headless_meta(path: &Path, session: &str) -> Value {
    let code = match std::fs::read(path) {
        Ok(raw) => match serde_json::from_slice::<Value>(&raw) {
            Ok(v) => return v,
            Err(e) => format!("list_headless_meta_invalid:{:?}", e.classify()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Value::Null,
        Err(e) => format!("list_headless_meta_unreadable:{:?}", e.kind()),
    };
    list_facts::note("rust.list_file_rejected", session, code, "sidecar da sessão sem terminal ilegível");
    Value::Null
}

/// As janelas de uso que o agente disse ao ator. A que já virou sai: a sessão parada não relê, e o número era do período
/// anterior.
fn live_windows(view: &Value, now: f64) -> Vec<UsageWindow> {
    let mut windows: Vec<UsageWindow> = serde_json::from_value(view["usage_windows"].clone()).unwrap_or_default();
    windows.retain(|window| window.reset_ts.is_none_or(|at| at > now));
    windows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_usage_window_that_already_reset_leaves_the_row() {
        let view = json!({"usage_windows": [{"label": "5h", "pct": 80.0, "reset_ts": 100.0}, {"label": "7d", "pct": 18.0, "reset_ts": 900.0}, {"label": "30d", "pct": 5.0, "reset_ts": null}]});
        assert_eq!(live_windows(&view, 100.0).iter().map(|window| window.label.as_str()).collect::<Vec<_>>(), ["7d", "30d"]);
        assert!(live_windows(&json!({"usage_windows": null}), 100.0).is_empty());
    }

    #[test]
    fn claude_lock_dirs_are_not_account_dirs() {
        for name in [".claude", ".claude-jefferson", ".claude-200-04", ".claude-x.lockado"] {
            assert!(account_dir_name(name), "{name}");
        }
        for name in [".claude.json.lock", ".claude.lock", ".claude-200-01.lock", ".codex", "claude"] {
            assert!(!account_dir_name(name), "{name}");
        }
    }

    #[tokio::test]
    async fn real_round_rebuilds_rows_and_keeps_only_same_life_projection_on_error() {
        use crate::interactions::InteractionBinding;
        use crate::state::facts::{PluginFacts, PluginReading};
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs { home: tmp.path().into(), claude: tmp.path().join(".claude"), codex_home: tmp.path().join(".codex"),
            pi_sessions: tmp.path().join("pi"), omp_config: tmp.path().join("omp"), omp_agent: tmp.path().join("omp/agent"), kimi_home: tmp.path().join("kimi") };
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: Some(dirs) }, FactsClient::new());
        let row = || serde_json::from_value::<SessionRow>(json!({"name":"s","provider":"claude","headless":true,"lifecycle_id":"k"})).unwrap();
        // A descoberta semeada vale por `DISCOVER_TTL`; no Windows a recusa do endereço dos fatos leva ~2 s
        // por rodada e a seguinte redescobriria pelo multiplexador real. Cada rodada parte da mesma linha.
        let seed = || async { *bridge.discovery.lock().await = Some(Discovery { at: Instant::now(), wall: wall_now(), epoch: 0, fresh: true,
            rows: Arc::new(vec![row()]), agent_pids: Arc::default(), panes: Arc::default(), children: Arc::default(), partial: false }); };
        seed().await;
        let binding = InteractionBinding { key: "k".into(), conversation: "sid".into(), generation: 1 };
        let local = PluginFacts { plugin_state: None, waiter_open: true, heartbeat_age_ms: Some(0), question: None,
            questions: vec![json!({"id":"perm:a","interaction_id":"a","questions":[],"tool":"Bash","resumo":"cmd"})], suggestion: "".into() };
        let reading = |life: InteractionBinding, facts| BTreeMap::from([("s".into(), Ok(PluginReading { binding: life, facts }))]);
        *lock(&bridge.test_plugins) = Some(reading(binding.clone(), Ok(local.clone())));
        let first = bridge.produce_round(&ProduceFacts::default()).await.unwrap().0;
        assert_eq!(first.rows[0].interaction_id.as_deref(), Some("a"));
        let mut ambiguous = local;
        ambiguous.questions.push(json!({"id":"perm:b","interaction_id":"b","questions":[],"tool":"Bash","resumo":"cmd"}));
        *lock(&bridge.test_plugins) = Some(reading(binding.clone(), Ok(ambiguous)));
        seed().await;
        let rebuilt = bridge.produce_round(&ProduceFacts::default()).await.unwrap().0;
        // Decisão P21: duas permissões seguradas saem uma de cada vez, sem problema na linha.
        assert_eq!(rebuilt.rows[0].interaction_id.as_deref(), Some("a"));
        assert_ne!(rebuilt.rows[0].problema.as_deref(), Some(INTERACTION_UNAVAILABLE), "nunca o problema no lugar do cartão");
        *lock(&bridge.test_plugins) = Some(reading(InteractionBinding { generation: 2, ..binding }, Err("plugin_store_unavailable".into())));
        seed().await;
        let next = bridge.produce_round(&ProduceFacts::default()).await.unwrap().0;
        assert!(next.rows[0].interaction_id.is_none(), "rodada nova não herda cartão da geração anterior");
    }

    /// Com a fonte do plugin ligada, a vida da linha Claude segue `k:<chave>`: sem o prefixo o retrato
    /// do runtime não acha a linha sem terminal e ela aparece parada.
    #[tokio::test]
    async fn plugin_reading_keeps_the_k_life_and_the_runtime_snapshot_of_a_headless_claude() {
        use crate::interactions::InteractionBinding;
        use crate::state::facts::{PluginFacts, PluginReading};
        struct Snapshot;
        impl HeadlessSource for Snapshot {
            fn snapshots(&self) -> futures_util::future::BoxFuture<'_, BTreeMap<String, Value>> {
                Box::pin(async { BTreeMap::from([("k".to_owned(),
                    json!({"key":"k","generation":1,"error":null,"view":{"alive":true,"headless":true,"public_state":{"state":"working","status_line":"opus"}}}))]) })
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs { home: tmp.path().into(), claude: tmp.path().join(".claude"), codex_home: tmp.path().join(".codex"),
            pi_sessions: tmp.path().join("pi"), omp_config: tmp.path().join("omp"), omp_agent: tmp.path().join("omp/agent"), kimi_home: tmp.path().join("kimi") };
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: Some(dirs) }, FactsClient::new());
        bridge.set_runtime(Arc::new(Snapshot));
        bridge.set_plugin_runtime(Arc::new(crate::runtime::gateway::RuntimeRegistry::new("instance".into())));
        let row = serde_json::from_value::<SessionRow>(json!({"name":"s","provider":"claude","headless":true,"lifecycle_id":"k:k"})).unwrap();
        *bridge.discovery.lock().await = Some(Discovery { at: Instant::now(), wall: wall_now(), epoch: 0, fresh: true,
            rows: Arc::new(vec![row]), agent_pids: Arc::default(), panes: Arc::default(), children: Arc::default(), partial: false });
        let local = PluginFacts { plugin_state: None, waiter_open: true, heartbeat_age_ms: Some(0), question: None, questions: vec![], suggestion: "".into() };
        let binding = InteractionBinding { key: "k".into(), conversation: "sid".into(), generation: 1 };
        *lock(&bridge.test_plugins) = Some(BTreeMap::from([("s".into(), Ok(PluginReading { binding, facts: Ok(local) }))]));
        let produced = bridge.produce_round(&ProduceFacts::default()).await.unwrap().0;
        assert_eq!(produced.rows[0].lifecycle_id.as_deref(), Some("k:k"));
        assert_eq!(produced.rows[0].status_line.as_deref(), Some("opus"), "o retrato do runtime chega à linha");
    }

    /// A permissão que o plugin segura num Claude com terminal sai do `plugin::Store` do Rust, sem fato do
    /// Python (o desta ponte nem responde): o pane não desenha cartão e a lista ainda mostra a pergunta.
    #[tokio::test]
    async fn held_permission_of_a_terminal_claude_comes_from_the_rust_store() {
        use crate::interactions::InteractionBinding;
        use crate::state::facts::{PluginFacts, PluginReading};
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs { home: tmp.path().into(), claude: tmp.path().join(".claude"), codex_home: tmp.path().join(".codex"),
            pi_sessions: tmp.path().join("pi"), omp_config: tmp.path().join("omp"), omp_agent: tmp.path().join("omp/agent"), kimi_home: tmp.path().join("kimi") };
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: Some(dirs) }, FactsClient::new());
        let row = serde_json::from_value::<SessionRow>(json!({"name":"t","provider":"claude","headless":false,"lifecycle_id":"k"})).unwrap();
        *bridge.discovery.lock().await = Some(Discovery { at: Instant::now(), wall: wall_now(), epoch: 0, fresh: true,
            rows: Arc::new(vec![row]), agent_pids: Arc::default(), panes: Arc::default(), children: Arc::default(), partial: false });
        let binding = InteractionBinding { key: "k".into(), conversation: "sid".into(), generation: 1 };
        let local = PluginFacts { plugin_state: None, waiter_open: true, heartbeat_age_ms: Some(0), question: None,
            questions: vec![json!({"id":"perm:a","interaction_id":"shown-a","questions":[],"tool":"Bash","resumo":"ls"})], suggestion: "".into() };
        *lock(&bridge.test_plugins) = Some(BTreeMap::from([("t".into(), Ok(PluginReading { binding, facts: Ok(local) }))]));
        let produced = bridge.produce_round(&ProduceFacts::default()).await.unwrap().0;
        let row = &produced.rows[0];
        assert_eq!((row.state.as_str(), row.question.as_deref(), row.interaction_id.as_deref()),
            ("awaiting_input", Some("Bash: ls"), Some("shown-a")));
        assert_eq!(row.options.as_deref(), Some(&["Yes".to_owned(), "No".to_owned()][..]));
    }

    /// Parity M14: permissão segurada pelo plugin troca "trabalhando" por "aguardando" e desfaz a travada,
    /// que só vale para "trabalhando" (sem isso sai o aviso e o push de travada).
    #[test]
    fn held_permission_is_awaiting_not_stalled() {
        use crate::interactions::InteractionBinding;
        use crate::state::facts::{PluginFacts, PluginReading};
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        let mut rows = vec![serde_json::from_value::<SessionRow>(json!({"name":"s","provider":"claude","state":"working","stalled":true})).unwrap()];
        let local = PluginFacts { plugin_state: None, waiter_open: true, heartbeat_age_ms: Some(0), question: None,
            questions: vec![json!({"id":"perm:a","interaction_id":"a","questions":[],"tool":"Bash","resumo":"cmd"})], suggestion: "".into() };
        let binding = InteractionBinding { key: "k".into(), conversation: "sid".into(), generation: 1 };
        bridge.project_plugins(&mut rows, &BTreeMap::from([("s".into(), Ok(PluginReading { binding, facts: Ok(local) }))]));
        assert_eq!((rows[0].state.as_str(), rows[0].stalled), ("awaiting_input", false));
    }

    /// O problema da linha só sai depois de valer pelo prazo, reconferido a cada rodada; resolvido some na
    /// hora, e o estado da linha não espera.
    #[tokio::test(start_paused = true)]
    async fn a_row_problem_shows_only_after_it_held() {
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        bridge.set_problem_hold(crate::problem_gate::HOLD);
        let round = |problema: Option<&str>| {
            let mut rows = vec![serde_json::from_value::<SessionRow>(json!({"name":"s","provider":"claude","state":"dead","problema":problema})).unwrap()];
            bridge.gate_problems(&mut rows, true);
            (rows[0].state.clone(), rows[0].problema.clone())
        };
        assert_eq!(round(Some("headless_processo_caiu")), ("dead".into(), None), "o estado sai já, o problema espera");
        tokio::time::advance(std::time::Duration::from_millis(1500)).await;
        assert_eq!(round(Some("headless_processo_caiu")).1, None);
        tokio::time::advance(std::time::Duration::from_millis(1500)).await;
        assert_eq!(round(Some("headless_processo_caiu")).1.as_deref(), Some("headless_processo_caiu"), "duas rodadas e o prazo: sai");
        assert_eq!(round(None).1, None, "resolvido some na hora");
    }

    /// Diagnóstico sai da linha na hora e não passa à conversa (`Shown`); a pergunta sem identidade só fica na
    /// tela com a sessão esperando a pessoa (P1). O código vai ao diário da lista.
    #[tokio::test]
    async fn a_diagnostic_row_problem_never_shows() {
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        bridge.set_problem_hold(std::time::Duration::ZERO);
        let round = |state: &str, problema: &str| {
            let mut rows = vec![serde_json::from_value::<SessionRow>(json!({"name":"diag-row","provider":"claude","state":state,"problema":problema})).unwrap()];
            bridge.gate_problems(&mut rows, true);
            (rows[0].state.clone(), rows[0].problema.clone())
        };
        assert_eq!(round("idle", "list_facts_unavailable"), ("idle".into(), None), "fatos velhos: fora da tela");
        assert_eq!(bridge.shown.get("diag-row"), None, "a conversa não herda diagnóstico");
        assert!(list_facts::notes_for("diag-row").iter().any(|code| code == "list_facts_unavailable"), "o diário recebe o código");
        assert_eq!(round("working", INTERACTION_UNAVAILABLE).1, None, "P1: fora da espera, diário");
        assert_eq!(round("awaiting_input", INTERACTION_UNAVAILABLE).1.as_deref(), Some(INTERACTION_UNAVAILABLE), "P1: esperando a pessoa, tela");
        assert_eq!(round("idle", "headless_processo_caiu").1.as_deref(), Some("headless_processo_caiu"), "de tela segue saindo");
    }

    /// Mensagem presa e fatos do plugin indisponíveis juntos: a linha leva a mensagem presa, que o portão mostra;
    /// o erro do plugin, que é diagnóstico ou pergunta sem identidade, não a tapa.
    #[test]
    fn a_stuck_message_wins_over_unavailable_plugin_facts() {
        use crate::interactions::InteractionBinding;
        use crate::state::facts::PluginReading;
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        let stuck = || vec![serde_json::from_value::<SessionRow>(json!({"name":"stuck-wins","provider":"claude","state":"working","problema":"terminal_input_stalled"})).unwrap()];
        let mut rows = stuck();
        bridge.project_plugins(&mut rows, &BTreeMap::from([("stuck-wins".into(), Err("plugin_store_unavailable".into()))]));
        assert_eq!(rows[0].problema.as_deref(), Some("terminal_input_stalled"), "leitura do plugin que falhou");
        let mut rows = stuck();
        let binding = InteractionBinding { key: "k".into(), conversation: "sid".into(), generation: 1 };
        bridge.project_plugins(&mut rows, &BTreeMap::from([("stuck-wins".into(), Ok(PluginReading { binding, facts: Err("runtime_binding".into()) }))]));
        assert_eq!(rows[0].problema.as_deref(), Some("terminal_input_stalled"), "fatos do plugin que não vieram");
        // O erro que ficou fora da linha vai ao diário.
        let notes = list_facts::notes_for("stuck-wins");
        for code in ["plugin_store_unavailable", "runtime_binding"] { assert!(notes.iter().any(|noted| noted == code), "{code} no diário: {notes:?}"); }
    }

    /// Decisão M11: a pergunta que o plugin segura chega ao card com o formulário e o ID dele, para o `/answer`.
    #[test]
    fn held_ask_question_reaches_the_row_as_a_form() {
        use crate::interactions::InteractionBinding;
        use crate::state::facts::{PluginFacts, PluginReading};
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        let mut rows = vec![serde_json::from_value::<SessionRow>(json!({"name":"s","provider":"claude","state":"working"})).unwrap()];
        let form = json!({"id":"ask:t1","interaction_id":"form-a","questions":[{"header":"H","question":"Qual?","multiSelect":false,"options":[{"label":"A","description":""}]}]});
        let local = PluginFacts { plugin_state: None, waiter_open: true, heartbeat_age_ms: Some(0), question: None, questions: vec![form], suggestion: "".into() };
        let binding = InteractionBinding { key: "k".into(), conversation: "sid".into(), generation: 1 };
        bridge.project_plugins(&mut rows, &BTreeMap::from([("s".into(), Ok(PluginReading { binding, facts: Ok(local) }))]));
        let row = &rows[0];
        assert_eq!(row.state, "awaiting_input");
        let form = row.ask_form.as_ref().expect("formulário na linha");
        assert_eq!((form["interaction_id"].as_str(), form["request_id"].as_str()), (Some("form-a"), Some("ask:t1")));
        assert_eq!(form["questions"][0]["question"], "Qual?");
    }

    /// Parity M12: o código interno de identidade vai ao diário; a linha leva o código com frase.
    #[test]
    fn internal_interaction_codes_become_the_public_one() {
        let mut rows = vec![serde_json::from_value::<SessionRow>(json!({"name":"m12-row","provider":"claude","problema":"askq_pane_mismatch"})).unwrap()];
        public_problems(&mut rows);
        assert_eq!(rows[0].problema.as_deref(), Some(INTERACTION_UNAVAILABLE));
        assert!(list_facts::notes_for("m12-row").iter().any(|code| code == "askq_pane_mismatch"));
    }

    /// Parity A5: o problema do runtime das linhas Claude chega à classificação. Sem terminal, o do
    /// lançador (Python); com terminal, o do ator do Rust, e nunca o eco velho do Python.
    #[test]
    fn claude_runtime_problems_reach_the_rows() {
        let row = |name: &str, provider: &str, headless: bool| serde_json::from_value::<SessionRow>(json!({"name":name,"provider":provider,"headless":headless})).unwrap();
        let rows = [row("hl", "claude", true), row("term", "claude", false), row("calm", "claude", false), row("pi", "pi", false)];
        let python = BTreeMap::from([("hl".into(), "headless_sem_login".into()), ("calm".into(), "runtime_falhou".into()), ("pi".into(), "x".into())]);
        let terminal = BTreeMap::from([("term".into(), "terminal_input_composer_busy".into())]);
        let problems = claude_problems(&rows, &python, &terminal);
        assert_eq!(problems.get("hl").map(String::as_str), Some("headless_sem_login"));
        assert_eq!(problems.get("term").map(String::as_str), Some("terminal_input_composer_busy"));
        assert_eq!(problems.get("calm"), None, "com terminal o Python não decide");
        assert_eq!(problems.get("pi").map(String::as_str), Some("x"));
    }

    #[test]
    fn git_reruns_on_ref_change_or_idle_ceiling_only() {
        let now = Instant::now();
        let fp = Some(vec![1u128, 2]);
        let gate = GitGate { at: now, fingerprint: fp.clone() };
        assert!(git_due(None, &fp, now), "pasta nova");
        assert!(!git_due(Some(&gate), &fp, now + Duration::from_secs(29)), "sem mudança no fingerprint espera o teto");
        assert!(git_due(Some(&gate), &Some(vec![1, 3]), now), "commit, push, fetch ou git add");
        assert!(git_due(Some(&gate), &fp, now + GIT_IDLE_REFRESH), "edição solta na working tree aparece no teto");
    }

    #[test]
    fn runtime_view_reaches_codex_headless_rows() {
        let row = |name: &str, provider: &str, headless: bool| -> SessionRow { serde_json::from_value(serde_json::json!({
            "name": name, "provider": provider, "headless": headless, "lifecycle_id": format!("k:{name}")})).unwrap() };
        let rows = [row("cl", "claude", true), row("cx", "codex", true), row("tui", "codex", false), row("ct", "claude", false), row("py", "codex", false)];
        // `tui` tem ator no Rust (chave no retrato): ele publica. `py` segue com o Python; Claude com terminal tem o `Monitor`.
        let by_key = ["cl", "cx", "tui", "ct"].map(|k| (k.to_owned(), Value::Null)).into_iter().collect();
        assert_eq!(headless_by_name(&rows, by_key).into_keys().collect::<Vec<_>>(), ["cl", "cx", "tui"]);
    }

    #[test]
    fn guarded_change_never_waits_for_the_holder_and_lands_before_the_next_read() {
        let g: Arc<Guarded<Vec<&'static str>>> = Arc::default();
        let (held, release) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let holder = {
            let g = g.clone();
            std::thread::spawn(move || g.with(|v| {
                v.push("rodada");
                held.0.send(()).unwrap();
                release.1.recv().unwrap();
            }))
        };
        held.1.recv().unwrap();
        g.apply(|v| v.push("seed"));
        release.0.send(()).unwrap();
        holder.join().unwrap();
        assert_eq!(g.with(|v| v.clone()), ["rodada", "seed"]);
        g.apply(|v| v.push("livre"));
        assert_eq!(*lock(&g.value), ["rodada", "seed", "livre"], "valor livre: aplicado na hora");
    }

    #[test]
    fn session_gone_for_a_while_leaves_the_caches() {
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "tmux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        let row = |n: &str| serde_json::from_value::<SessionRow>(json!({"name": n})).unwrap();
        let t0 = Instant::now();
        bridge.prune_gone(&[row("a"), row("b")], t0);
        bridge.seed("a", "/x/a.jsonl");
        bridge.seed("b", "/x/b.jsonl");
        let cached = || bridge.caches.resolver.with(|r| r.cached().keys().cloned().collect::<Vec<_>>());
        bridge.prune_gone(&[row("b")], t0 + Duration::from_secs(5));
        assert_eq!(cached(), ["a", "b"], "uma rodada fora não esquece");
        bridge.prune_gone(&[row("b")], t0 + FORGET_AFTER + Duration::from_secs(1));
        assert_eq!(cached(), ["b"]);
    }

    #[test]
    fn live_jsonl_is_certain_only_when_every_page_publisher_has_a_transcript() {
        let bridge = ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "tmux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new());
        let row = |name: &str, provider: &str, jsonl: Option<&str>|
            serde_json::from_value::<SessionRow>(json!({"name": name, "provider": provider, "jsonl": jsonl})).unwrap();
        assert!(bridge.live_jsonl().is_none(), "lista nunca aberta");
        bridge.record_live(&[row("a", "claude", Some("/t/a.jsonl")), row("b", "claude", None)], true);
        assert!(bridge.live_jsonl().is_none(), "Claude sem transcript");
        bridge.record_live(&[row("c", "codex", None)], true);
        assert!(bridge.live_jsonl().is_none(), "Codex sem transcript");
        bridge.record_live(&[row("a", "claude", Some("/t/a.jsonl")), row("p", "pi", None), row("k", "kimi", None)], true);
        assert_eq!(bridge.live_jsonl(), Some(HashSet::from(["/t/a.jsonl".to_owned()])), "Pi e Kimi não publicam página");
        bridge.record_live(&[row("a", "claude", Some("/t/a.jsonl"))], false);
        assert!(bridge.live_jsonl().is_none(), "fatos falharam");
        bridge.record_live(&[row("a", "claude", Some("/t/a.jsonl"))], true);
        if let Some(old) = Instant::now().checked_sub(LIVE_FRESH + Duration::from_secs(1)) {
            lock(&bridge.live_jsonl).as_mut().unwrap().0 = old;
            assert!(bridge.live_jsonl().is_none(), "rodada velha não vale");
        }
    }

    /// Rodada falsa que conta as vezes e só termina quando o teste solta uma licença.
    fn gated_bridge(names: &[&str]) -> (Arc<ListBridge>, Arc<AtomicU32>, Arc<tokio::sync::Semaphore>) {
        let bridge = Arc::new(ListBridge::new(ListEnv { mux: Mux::default(), capture_program: "missing-test-mux".into(),
            procs: Arc::new(procs::SystemProcs::default()), dirs: None }, FactsClient::new()));
        let (rounds, gate) = (Arc::new(AtomicU32::new(0)), Arc::new(tokio::sync::Semaphore::new(0)));
        let rows: Vec<SessionRow> = names.iter().map(|n| serde_json::from_value(json!({"name": n, "provider": "claude"})).unwrap()).collect();
        let (r, g) = (rounds.clone(), gate.clone());
        *lock(&bridge.test_round) = Some(Arc::new(move || {
            let (r, g, rows) = (r.clone(), g.clone(), rows.clone());
            Box::pin(async move {
                r.fetch_add(1, Ordering::SeqCst);
                g.acquire().await.unwrap().forget();
                Ok(Produced { rows: Arc::new(rows), facts: Arc::new(ListFacts { unknown: false, ..Default::default() }), facts_ok: true })
            })
        }));
        (bridge, rounds, gate)
    }

    async fn until_rounds(rounds: &AtomicU32, n: u32) {
        while rounds.load(Ordering::SeqCst) < n { tokio::task::yield_now().await; }
    }

    /// Rodada mais lenta que o `SNAPSHOT_TTL` (psmux lento): quem esperou por ela a
    /// reaproveita, em vez de cada um na fila fazer a sua.
    #[tokio::test(start_paused = true)]
    async fn who_waited_for_a_slow_round_reuses_it() {
        let (bridge, rounds, gate) = gated_bridge(&["a"]);
        let first = tokio::spawn({ let b = bridge.clone(); async move { b.snapshot().await } });
        until_rounds(&rounds, 1).await;
        let second = tokio::spawn({ let b = bridge.clone(); async move { b.snapshot().await } });
        for _ in 0..10 { tokio::task::yield_now().await; }
        tokio::time::advance(SNAPSHOT_TTL + Duration::from_secs(1)).await;
        gate.add_permits(2);
        assert!(first.await.unwrap().is_ok() && second.await.unwrap().is_ok());
        assert_eq!(rounds.load(Ordering::SeqCst), 1, "uma rodada para os dois que pediram");
    }

    /// Com uma rodada em curso, achar a sessão usa a última lista boa recente sem esperar; nome
    /// ausente, lista invalidada ou velha demais esperam a rodada.
    #[tokio::test(start_paused = true)]
    async fn find_row_answers_from_the_last_good_list_during_a_round() {
        let (bridge, rounds, gate) = gated_bridge(&["a"]);
        gate.add_permits(1);
        bridge.snapshot().await.unwrap();
        tokio::time::advance(SNAPSHOT_TTL + Duration::from_secs(1)).await;
        let tick = tokio::spawn({ let b = bridge.clone(); async move { b.refresh().await } });
        until_rounds(&rounds, 2).await;
        let wait = Duration::from_millis(100);
        let row = tokio::time::timeout(wait, bridge.find_row("a")).await.expect("não espera a rodada em curso").unwrap();
        assert_eq!(row.map(|r| r.name).as_deref(), Some("a"));
        assert!(tokio::time::timeout(wait, bridge.find_row("b")).await.is_err(), "nome ausente espera a rodada nova");
        tokio::time::advance(LOCATE_STALE).await;
        assert!(tokio::time::timeout(wait, bridge.find_row("a")).await.is_err(), "lista velha demais não serve");
        assert!(bridge.recent_row("a", Duration::MAX).is_some(), "sem limite de idade, ainda diz quem era");
        gate.add_permits(1);
        tick.await.unwrap().unwrap();
        bridge.invalidate();
        assert!(bridge.recent_row("a", Duration::MAX).is_none(), "outra sessão pode ter o nome agora");
        let held = tokio::spawn({ let b = bridge.clone(); async move { b.refresh().await } });
        until_rounds(&rounds, 3).await;
        assert!(tokio::time::timeout(wait, bridge.find_row("a")).await.is_err(), "invalidada, a lista de antes não serve");
        gate.add_permits(10);
        held.await.unwrap().unwrap();
    }

    #[test]
    fn unreadable_headless_sidecar_reaches_the_diary() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hl-bridge-test.json");
        assert_eq!(headless_meta(&path, "hl-bridge-test"), Value::Null, "ausente é normal");
        assert!(list_facts::notes_for("hl-bridge-test").is_empty());
        std::fs::write(&path, "{").unwrap();
        assert_eq!(headless_meta(&path, "hl-bridge-test"), Value::Null);
        assert_eq!(list_facts::notes_for("hl-bridge-test"), ["list_headless_meta_invalid:Eof"]);
    }
}
