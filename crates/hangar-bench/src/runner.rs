//! A rodada: para cada execução (caso × competidor), cópia → `setup` → sessão no servidor → espera →
//! resposta → fechamento → diff → nota → uso → `record.json`, com um evento por fase. No máximo
//! `parallel` sessões vivas; Ctrl+C ou SIGTERM fecham as vivas antes de sair.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hangar_costs::pricing::Pricing;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::copy::{self, PreparedCopy};
use crate::driver::{self, BenchEnv, Closed, Driver, DriverError, OpenSpec};
use crate::duel::asks::{self, Ask};
use crate::duel::page::{self, PageError, Wanted};
use crate::error::ExecError;
use crate::grade;
use crate::junit::Results;
use crate::leak::{self, Patterns};
use crate::quota;
use crate::record::{EffectiveRecord, EventLog, EventSummary, FileChange, Record, RunPaths, exec_id, graded, session_name};
use crate::standby::{Control, Paused};
use crate::suite::{Case, Competitor, Harness, Suite};
use crate::usage::{self, EffortCheck};

/// Os eventos da sessão de um pedido livre, na pasta da execução.
pub(crate) const CHAT_FILE: &str = "chat.json";

/// Ritmo da espera. Os testes encurtam tudo.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// Intervalo entre leituras da lista.
    pub poll: Duration,
    /// Tempo seguido em `idle`, depois de trabalhar, para dar a execução por terminada.
    pub settle: Duration,
    /// Espera antes de ler o transcript: o harness ainda grava a última resposta.
    pub read_delay: Duration,
    /// Leituras seguidas sem a sessão na lista para dá-la por caída.
    pub missing_polls: u32,
    /// Tempo seguido de um problema com a sessão parada para dá-lo por erro: o servidor tenta de novo sozinho
    /// o que é passageiro (`codex_sem_conexao`).
    pub problem_grace: Duration,
    /// Quanto a lista é relida, depois de uma abertura sem resposta, à espera da sessão que o servidor ainda
    /// pode criar.
    pub open_linger: Duration,
}

impl Timing {
    pub(crate) const REAL: Self = Self {
        poll: Duration::from_secs(5),
        settle: Duration::from_secs(10),
        read_delay: usage::READ_DELAY,
        missing_polls: 6,
        problem_grace: Duration::from_secs(60),
        open_linger: Duration::from_secs(30),
    };
}

/// Tudo que a rodada precisa, já resolvido e conferido.
pub(crate) struct Plan {
    pub paths: RunPaths,
    pub suite: Suite,
    pub cases: Vec<Case>,
    pub competitors: Vec<Competitor>,
    pub env: BenchEnv,
    pub repos: Vec<(String, PathBuf)>,
    pub parallel: usize,
    /// Execuções de cada par caso × competidor (`--repeat`, 1 ou mais).
    pub repeat: u32,
    pub keep_copies: bool,
    /// `<cli> --version` por harness (`run.json`).
    pub versions: BTreeMap<String, Option<String>>,
    pub timing: Timing,
    pub pricing: Arc<Pricing>,
    pub isolation: RunIsolation,
    /// Os pedidos do duelo de layout, na ordem de `cases`; `None` na rodada de testes.
    pub duel: Option<Vec<Ask>>,
}

impl Plan {
    /// O que se espera de cada agente; nulo na rodada de testes. Os pedidos de uma rodada são todos do mesmo tipo.
    fn wanted(&self) -> Option<Wanted> {
        self.duel.as_ref()?.first().map(Wanted::of)
    }
}

/// O envelope de leitura da rodada.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunIsolation {
    /// `bwrap`, `sandbox-exec` ou `none` (`run.json`).
    pub name: String,
    /// Por que a máquina não isola e como resolver.
    pub reason: Option<String>,
    /// O que some de toda execução; `None` = sem envelope.
    pub hide: Option<Vec<PathBuf>>,
}

/// Confere a máquina e junta o que some de toda execução (a suíte, as cópias, os registros e os clones, com as
/// worktrees deles). Sem envelope, avisa antes de a rodada começar: a nota não prova que o agente ficou na cópia.
pub(crate) async fn isolation(paths: &RunPaths, suite: &Path, repos: &[(String, PathBuf)]) -> RunIsolation {
    let probed = tokio::task::spawn_blocking(hangar_bench_isolation::probe).await;
    let mechanism = match probed {
        Ok(Ok(mechanism)) => mechanism,
        Ok(Err(why)) => return unisolated(format!("{}; para isolar, {}", why.reason, why.fix)),
        Err(error) => return unisolated(error.to_string()),
    };
    let mut hide = vec![suite.to_owned(), paths.work_root.clone(), paths.root.clone()];
    for (_, clone) in repos {
        hide.push(clone.clone());
        // A worktree do clone tem a mesma história, com a solução.
        match copy::git(clone, ["worktree", "list", "--porcelain"]).await {
            Ok(list) => hide.extend(String::from_utf8_lossy(&list).lines().filter_map(|line| line.strip_prefix("worktree ")).map(PathBuf::from)),
            Err(error) => return unisolated(format!("as worktrees de {} não se listaram: {error}", clone.display())),
        }
    }
    RunIsolation { name: mechanism.name().to_owned(), reason: None, hide: Some(hide) }
}

fn unisolated(why: String) -> RunIsolation {
    eprintln!("hangar-server bench: aviso: as execuções desta rodada rodam sem isolamento de leitura ({why}); o registro grava isolation \"none\"");
    RunIsolation { name: "none".to_owned(), reason: Some(why), hide: None }
}

/// Uma execução da fila.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exec {
    pub case: usize,
    pub competitor: usize,
    /// Qual repetição do par (1 a `Plan::repeat`).
    pub repeat: u32,
    pub id: String,
    pub session: String,
}

/// Fim de uma execução, para o resumo impresso.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExecResult {
    pub exec_id: String,
    /// `None`: não chegou ao `record.json` (a retomada refaz).
    pub status: Option<&'static str>,
    pub pct: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Summary {
    pub results: Vec<ExecResult>,
    pub interrupted: bool,
    /// Sessões que não fecharam no fim (o servidor recusou ou não confirmou).
    pub left_open: Vec<String>,
    /// Eventos que não gravaram em `events.jsonl`.
    pub events_lost: usize,
    /// O teto parou a fila: nenhuma execução nova abriu depois dele, com o motivo.
    pub capped: Option<CapStop>,
    /// Quem não conseguiu iniciar e ainda tem execução esperando.
    pub paused: Vec<Paused>,
}

/// Por que a rodada não abre mais nada.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CapStop {
    pub reason: String,
    /// Continuar com um limite novo resolve, e aceita estas execuções sem valor em US$; nulo quando o limite não resolve.
    pub accepts: Option<BTreeSet<String>>,
}

impl CapStop {
    pub(crate) const fn plain(reason: String) -> Self {
        Self { reason, accepts: None }
    }
}

impl Summary {
    /// A página chegou depois do resultado, que passa a dizer o que ficou no registro. O erro do próprio agente continua.
    fn settle(&mut self, exec_id: &str, late: page::Late) {
        let Some(result) = self.results.iter_mut().find(|result| result.exec_id == exec_id) else { return };
        result.status = Some(late.status);
        if result.error == Some(PageError::Unclosed.to_string()) {
            result.error = late.error;
        }
    }

    /// 130 no Ctrl+C; 1 com execução sem registro ou esperando, sessão que não fechou ou evento perdido; senão 0.
    pub(crate) fn exit_code(&self) -> std::process::ExitCode {
        if self.interrupted {
            return std::process::ExitCode::from(130);
        }
        let recorded = self.results.iter().filter(|result| result.status.is_some()).count();
        if recorded < self.results.len() || !self.left_open.is_empty() || self.events_lost > 0 || self.capped.is_some() || !self.paused.is_empty() {
            std::process::ExitCode::from(1)
        } else {
            std::process::ExitCode::SUCCESS
        }
    }
}

/// Ordem da fila: caso a caso, cada repetição com os competidores intercalados (com `--parallel 2` e dois
/// competidores, os dois rodam o mesmo caso ao mesmo tempo).
#[must_use]
pub(crate) fn plan_execs(plan: &Plan) -> Vec<Exec> {
    let repeat = plan.repeat.max(1);
    let mut out = Vec::with_capacity(plan.cases.len() * plan.competitors.len() * repeat as usize);
    for (case_index, case) in plan.cases.iter().enumerate() {
        for k in 1..=repeat {
            // Sem repetição, os nomes de antes: rodada antiga retoma com os mesmos.
            let suffix = (repeat > 1).then_some(k);
            for (competitor_index, competitor) in plan.competitors.iter().enumerate() {
                out.push(Exec {
                    case: case_index,
                    competitor: competitor_index,
                    repeat: k,
                    id: exec_id(&case.id, &competitor.id, suffix),
                    session: session_name(&plan.paths.run_id, &case.id, &competitor.id, suffix),
                });
            }
        }
    }
    out
}

/// Ctrl+C ou SIGTERM; sem como ouvir, nunca.
pub(crate) async fn interrupted() {
    #[cfg(unix)]
    {
        let terminate = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut signal) => {
                    signal.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            result = tokio::signal::ctrl_c() => if result.is_err() { std::future::pending::<()>().await },
            () = terminate => {}
        }
    }
    #[cfg(not(unix))]
    {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// O que todas as execuções dividem.
struct Shared<D> {
    driver: Arc<D>,
    plan: Arc<Plan>,
    events: EventLog,
    /// Sessões abertas e ainda não fechadas: nome → execução. Entra antes do pedido de abertura, para o
    /// Ctrl+C no meio dele também fechar.
    live: Mutex<BTreeMap<String, String>>,
    /// Nomes cujo pedido de abertura ainda não voltou: o servidor pode criar a sessão depois do fechamento.
    opening: Mutex<BTreeSet<String>>,
    /// Nomes cujo fechamento no fim da execução não se confirmou: a cópia do agente ficou por causa deles.
    unconfirmed: Mutex<BTreeSet<String>>,
    /// Execuções devolvidas sem registro com a sessão ainda aberta: a pasta delas só sai quando ela fechar.
    returned: Mutex<BTreeSet<String>>,
}

impl<D> Shared<D> {
    fn live(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        locked(&self.live)
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Abertura sem resposta (prazo, Ctrl+C): a sessão que o fechamento não achou ainda pode aparecer. Relê a lista
/// até `open_linger` e fecha a que aparecer; não apareceu numa lista que respondeu, não existe. Sem nenhuma
/// resposta da lista não dá para saber, e o fechamento fica por confirmar.
async fn close_late_open<D: Driver>(driver: &D, name: &str, timing: &Timing) -> Closed {
    let deadline = Instant::now() + timing.open_linger;
    let (mut answered, mut last_error) = (false, String::new());
    loop {
        match driver.list().await {
            Ok(rows) if rows.iter().any(|row| row.name == name) => return driver.close(name).await,
            Ok(_) => answered = true,
            Err(error) => last_error = error.to_string(),
        }
        if Instant::now() >= deadline {
            return if answered { Closed::Gone } else { Closed::Failed(format!("lista indisponível durante a espera pela sessão: {last_error}")) };
        }
        tokio::time::sleep(timing.poll.min(deadline.saturating_duration_since(Instant::now()))).await;
    }
}

/// O que a retomada fez antes de rodar.
#[derive(Debug, Default)]
pub(crate) struct Leftovers {
    /// Execuções sem registro que não podem recomeçar: a sessão delas não fechou, e a cópia fica.
    pub blocked: BTreeSet<String>,
    /// Sessões de execuções já registradas que tinham ficado sem fechar e agora fecharam (a cópia saiu).
    pub closed_late: Vec<String>,
    /// Sessões que continuam sem fechar.
    pub still_open: Vec<String>,
    /// Eventos da retomada que não gravaram em `events.jsonl`.
    pub events_lost: usize,
}

/// Retomada: fecha, pelo nome, a sessão de cada execução sem `recorded` que ainda está no servidor, e também
/// a de execução registrada cujo último fechamento não se confirmou; esta, fechada, leva a cópia do agente.
pub(crate) async fn close_leftovers<D: Driver>(driver: &D, plan: &Plan, summary: &EventSummary) -> Leftovers {
    let events = match EventLog::open(&plan.paths.events_file()) {
        Ok(events) => Some(events),
        Err(error) => {
            eprintln!("hangar-server bench: events.jsonl: {error}");
            None
        }
    };
    // Sem o arquivo aberto, cada evento da retomada também conta como perdido.
    let unopened_lost = std::sync::atomic::AtomicUsize::new(0);
    let emit = |event: &str, exec: &str, extra: Value| {
        if let Some(events) = &events {
            events.emit(event, exec, extra);
        } else {
            unopened_lost.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    };
    let mut listed = None;
    for _ in 0..plan.timing.missing_polls.max(1) {
        match driver.list().await {
            Ok(rows) => {
                listed = Some(rows.into_iter().map(|row| row.name).collect::<BTreeSet<_>>());
                break;
            }
            Err(_) => tokio::time::sleep(plan.timing.poll).await,
        }
    }
    let mut out = Leftovers::default();
    for exec in plan_execs(plan) {
        let recorded = summary.recorded.contains(&exec.id);
        let unclosed = summary.unclosed.get(&exec.id);
        // A página que não deu para guardar com a sessão já fechada ficou na cópia, à espera de outra tentativa.
        let page_waits = recorded && plan.duel.is_some() && page::waits(&plan.paths.exec_dir(&exec.id));
        if recorded && unclosed.is_none() && !page_waits {
            continue;
        }
        let mut names = BTreeSet::new();
        if !recorded {
            names.insert(exec.session.clone());
            if let Some(name) = summary.sessions.get(&exec.id) {
                names.insert(name.clone());
            }
        }
        if let Some(name) = unclosed {
            names.insert(name.clone());
        }
        let mut all_closed = true;
        for name in names {
            // Fora da lista já fechou; sem a lista, fecha às cegas (nome que não existe volta como `Gone`).
            let closed = if listed.as_ref().is_some_and(|listed| !listed.contains(&name)) { Closed::Gone } else { driver.close(&name).await };
            emit("session_closed", &exec.id, json!({"session": name, "result": closed_label(&closed), "phase": "resume"}));
            if matches!(closed, Closed::KillUnconfirmed | Closed::Failed(_)) {
                all_closed = false;
                emit("failed", &exec.id, json!({"phase": "resume", "error": format!("a sessão {name} da tentativa anterior não fechou; a cópia fica")}));
                out.still_open.push(name);
            } else if recorded {
                out.closed_late.push(name);
            }
        }
        if !recorded && !all_closed {
            out.blocked.insert(exec.id.clone());
        }
        let mut keep = plan.keep_copies;
        if recorded
            && all_closed
            && let Err(error) = collect_late(plan, &exec.id).await
        {
            eprintln!("hangar-server bench: {}: a página não foi guardada: {error}", exec.id);
            emit("failed", &exec.id, json!({"phase": "page", "error": error}));
            keep = true;
        }
        // A execução registrada tinha guardado a cópia só porque a sessão podia seguir mexendo nela.
        if recorded && all_closed && !keep {
            let work = plan.paths.work_dir(&exec.id);
            if let Err(error) = copy::remove_entry(&work) {
                eprintln!("hangar-server bench: {}: a cópia {} não saiu: {error}", exec.id, work.display());
                emit("failed", &exec.id, json!({"phase": "cleanup", "error": error.to_string()}));
            }
        }
    }
    out.events_lost = events.as_ref().map_or_else(|| unopened_lost.load(std::sync::atomic::Ordering::Relaxed), EventLog::lost);
    out
}

/// No duelo, a página da execução registrada antes de a sessão dela fechar.
async fn collect_late(plan: &Plan, exec_id: &str) -> Result<Option<page::Late>, String> {
    let Some(wanted) = plan.wanted() else { return Ok(None) };
    let (copy, exec_dir) = (plan.paths.work_dir(exec_id).join("agent"), plan.paths.exec_dir(exec_id));
    tokio::task::spawn_blocking(move || page::collect_late(&copy, &exec_dir, wanted)).await.unwrap_or_else(|error| Err(error.to_string()))
}

/// Partidas seguidas que falharam para o competidor sair da fila: a primeira tem uma nova tentativa sozinha.
const START_FAILURES: u32 = 2;

/// As partidas que falharam em seguida de um competidor. `round` muda quando a conta recomeça: a falha de uma partida
/// de antes não conta na nova.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Streak {
    round: u32,
    failures: u32,
}

impl Streak {
    fn restart(&mut self) {
        *self = Self { round: self.round + 1, failures: 0 };
    }

    /// Duas execuções em paralelo que falham juntas são uma falha só: nenhuma delas viu a outra. `true` só na falha que
    /// chega ao limite: a de antes, terminando logo depois do Tentar de novo, não pausa outra vez.
    fn failed(&mut self, at_launch: Self) -> bool {
        let before = self.failures;
        if self.round == at_launch.round {
            self.failures = self.failures.max(at_launch.failures + 1);
        }
        before < START_FAILURES && self.failures >= START_FAILURES
    }
}

/// Como a tarefa de uma execução terminou.
enum ExecEnd {
    Finished(ExecResult),
    /// O agente não iniciou: sem registro. `requeue` falso quando a sessão não fechou e a cópia ainda pode estar em uso.
    /// `limited`: a conta chegou ao limite, e tentar de novo sozinho não resolve.
    NotStarted { reason: String, requeue: bool, limited: bool },
}

/// Por que a execução volta para a fila sem registro.
struct NotStarted {
    reason: String,
    /// O agente iniciou e a conta dele chegou ao limite.
    limited: bool,
}

/// Roda as execuções que não estão em `skip`. `interrupt` resolvido = Ctrl+C: as tarefas caem (os processos de
/// `setup` e nota com elas), as sessões vivas fecham e a rodada volta com `interrupted`.
///
/// # Errors
///
/// `events.jsonl` que não abre.
#[cfg(test)]
pub(crate) async fn run<D: Driver>(driver: Arc<D>, plan: Arc<Plan>, skip: &BTreeSet<String>, interrupt: impl Future<Output = ()>) -> std::io::Result<Summary> {
    run_capped(driver, plan, skip, interrupt, || std::future::ready(None), &Control::new(Vec::new(), Vec::new())).await
}

/// O [`run`] que pergunta ao `cap` antes de abrir cada execução: com um motivo, a fila para, as que já rodam
/// terminam e o resumo volta com `capped`. As execuções de quem está pausado no `control` esperam; quando só elas
/// sobram, a passada termina.
///
/// # Errors
///
/// `events.jsonl` que não abre.
pub(crate) async fn run_capped<D: Driver, F>(
    driver: Arc<D>,
    plan: Arc<Plan>,
    skip: &BTreeSet<String>,
    interrupt: impl Future<Output = ()>,
    mut cap: impl FnMut() -> F,
    control: &Control,
) -> std::io::Result<Summary>
where
    F: Future<Output = Option<CapStop>>,
{
    let events = EventLog::open(&plan.paths.events_file())?;
    let shared = Arc::new(Shared {
        driver,
        plan: plan.clone(),
        events,
        live: Mutex::new(BTreeMap::new()),
        opening: Mutex::new(BTreeSet::new()),
        unconfirmed: Mutex::new(BTreeSet::new()),
        returned: Mutex::new(BTreeSet::new()),
    });
    quota::record(shared.driver.as_ref(), &plan.paths.run_file(), quota::Phase::Start).await;
    let mut queue: VecDeque<Exec> = plan_execs(&plan).into_iter().filter(|exec| !skip.contains(&exec.id)).collect();
    let total = queue.len();
    let mut summary = Summary::default();
    let mut set = JoinSet::new();
    // A execução de cada tarefa, para a que não iniciou voltar à fila e a que cair entrar no resumo com o nome.
    let mut tasks: std::collections::HashMap<tokio::task::Id, (Exec, Streak)> = std::collections::HashMap::new();
    let mut streaks = vec![Streak::default(); plan.competitors.len()];
    let id_of = |exec: &Exec| plan.competitors[exec.competitor].id.as_str();
    let mut changes = control.subscribe();
    tokio::pin!(interrupt);
    loop {
        loop {
            let board = control.board();
            // Antes das vagas: com todas ocupadas, a falha antiga de quem acabou de voltar o pausaria de novo.
            for (streak, competitor) in streaks.iter_mut().zip(&plan.competitors) {
                if streak.failures >= START_FAILURES && !board.is_paused(&competitor.id) {
                    streak.restart();
                }
            }
            if summary.capped.is_some() || set.len() >= plan.parallel.max(1) {
                break;
            }
            queue.retain(|exec| !board.is_dropped(id_of(exec)));
            let Some(next) = queue.iter().position(|exec| !board.is_paused(id_of(exec))) else { break };
            // O registro de quem acabou de terminar já está em disco: o gasto dele conta para a próxima.
            if let Some(stop) = cap().await {
                eprintln!("hangar-server bench: {}; nenhuma execução nova abre", stop.reason);
                summary.capped = Some(stop);
                break;
            }
            let Some(exec) = queue.remove(next) else { break };
            eprintln!("hangar-server bench: começando {} (sessão {})", exec.id, exec.session);
            let launched = (exec.clone(), streaks[exec.competitor]);
            tasks.insert(set.spawn(run_exec(shared.clone(), exec)).id(), launched);
        }
        if set.is_empty() {
            let waiting: BTreeSet<&str> = queue.iter().map(id_of).collect();
            if summary.capped.is_some() || control.close(&waiting) {
                break;
            }
            continue;
        }
        tokio::select! {
            joined = set.join_next_with_id() => match joined {
                Some(Ok((task, end))) => {
                    let Some((exec, launched)) = tasks.remove(&task) else { continue };
                    let result = match end {
                        ExecEnd::Finished(result) => {
                            streaks[exec.competitor].restart();
                            result
                        }
                        ExecEnd::NotStarted { reason, requeue, limited } => {
                            if streaks[exec.competitor].failed(launched) || limited {
                                control.pause(id_of(&exec), &reason, limited);
                            }
                            if requeue {
                                eprintln!("hangar-server bench: {}: o agente não iniciou; a execução volta para a fila", exec.id);
                                let order = |exec: &Exec| (exec.case, exec.repeat, exec.competitor);
                                let at = queue.partition_point(|other| order(other) < order(&exec));
                                queue.insert(at, exec);
                                continue;
                            }
                            ExecResult { exec_id: exec.id, status: None, pct: None, error: Some(reason) }
                        }
                    };
                    eprintln!("hangar-server bench: [{}/{total}] {}", summary.results.len() + 1, result_line(&result));
                    summary.results.push(result);
                }
                Some(Err(error)) => {
                    let exec_id = tasks.remove(&error.id()).map(|(exec, _)| exec.id).unwrap_or_default();
                    shared.events.emit("failed", &exec_id, json!({"phase": "panic", "error": error.to_string()}));
                    let result = ExecResult { exec_id, status: None, pct: None, error: Some(format!("a tarefa caiu: {error}")) };
                    eprintln!("hangar-server bench: [{}/{total}] {}", summary.results.len() + 1, result_line(&result));
                    summary.results.push(result);
                }
                None => {}
            },
            _ = changes.changed() => {}
            () = &mut interrupt => {
                eprintln!("hangar-server bench: interrompido; fechando as sessões vivas");
                set.abort_all();
                while set.join_next().await.is_some() {}
                summary.interrupted = true;
                break;
            }
        }
    }
    let waiting: BTreeSet<&str> = queue.iter().map(id_of).collect();
    summary.paused = control.board().paused.into_iter().filter(|paused| waiting.contains(paused.competitor.as_str())).collect();
    // Também as de tarefa que caiu no meio.
    let leftover: Vec<(String, String)> = shared.live().iter().map(|(name, exec)| (name.clone(), exec.clone())).collect();
    for (name, exec) in leftover {
        let mut closed = shared.driver.close(&name).await;
        if closed == Closed::Gone && locked(&shared.opening).contains(&name) {
            closed = close_late_open(shared.driver.as_ref(), &name, &plan.timing).await;
        }
        shared.events.emit("session_closed", &exec, json!({"session": name, "result": closed_label(&closed), "phase": "interrupt"}));
        if !matches!(closed, Closed::Confirmed | Closed::Gone) {
            summary.left_open.push(name);
            continue;
        }
        shared.live().remove(&name);
        // A execução tinha guardado a pasta só porque a sessão podia seguir mexendo nela.
        let returned = locked(&shared.returned).contains(&exec);
        let mut keep = plan.keep_copies;
        if !returned {
            match collect_late(&plan, &exec).await {
                Ok(late) => late.into_iter().for_each(|late| summary.settle(&exec, late)),
                Err(error) => {
                    eprintln!("hangar-server bench: {exec}: a página não foi guardada: {error}");
                    shared.events.emit("failed", &exec, json!({"phase": "page", "error": error}));
                    // A página só existe na cópia: retomar a rodada tenta de novo.
                    keep = true;
                }
            }
        }
        let mut dirs = Vec::new();
        if locked(&shared.unconfirmed).contains(&name) && (returned || !keep) {
            dirs.push(plan.paths.work_dir(&exec));
        }
        if returned {
            dirs.push(plan.paths.exec_dir(&exec));
        }
        for dir in dirs {
            match copy::remove_entry(&dir) {
                Ok(()) => eprintln!("hangar-server bench: {exec}: a sessão {name} fechou no fim da rodada; {} saiu", dir.display()),
                Err(error) => {
                    eprintln!("hangar-server bench: {exec}: a pasta {} não saiu: {error}", dir.display());
                    shared.events.emit("failed", &exec, json!({"phase": "cleanup", "error": error.to_string()}));
                }
            }
        }
    }
    remove_if_empty(&plan.paths.run_work_dir());
    quota::record(shared.driver.as_ref(), &plan.paths.run_file(), quota::Phase::End).await;
    summary.events_lost = shared.events.lost();
    Ok(summary)
}

/// A pasta das cópias da rodada sai quando não sobrou cópia nela; a que ainda tem uma (sessão sem fechar,
/// `--keep-copies`) fica.
pub(crate) fn remove_if_empty(dir: &Path) {
    match std::fs::remove_dir(dir) {
        Err(error) if !matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty) => {
            eprintln!("hangar-server bench: a pasta {} não saiu: {error}", dir.display());
        }
        _ => {}
    }
}

fn result_line(result: &ExecResult) -> String {
    let status = result.status.unwrap_or("sem registro");
    let pct = result.pct.map_or_else(String::new, |pct| format!(" {pct:.1}%"));
    let error = result.error.as_deref().map_or_else(String::new, |error| format!(" — {}", error.lines().next().unwrap_or_default()));
    format!("{}: {status}{pct}{error}", result.exec_id)
}

pub(crate) fn closed_label(closed: &Closed) -> String {
    match closed {
        Closed::Confirmed => "closed".to_owned(),
        Closed::Gone => "gone".to_owned(),
        Closed::KillUnconfirmed => "kill_unconfirmed".to_owned(),
        Closed::Failed(detail) => format!("failed: {detail}"),
    }
}

/// Problema que o Codex sem terminal mostra quando a conta bate no limite de uso.
const CODEX_USAGE_LIMIT: &str = "codex_limite_uso";

/// O que a linha mostrava quando a espera deu a sessão por parada.
#[derive(Debug, Clone, Default)]
struct Halt {
    problem: Option<String>,
    /// `dead` ou `error`; senão, parada com um problema que não passou.
    dead: bool,
    replied: bool,
}

/// Os problemas do servidor que dizem que o agente não iniciou, no texto que a tela mostra.
fn start_problem(code: &str) -> Option<&'static str> {
    Some(match code {
        "headless_nao_subiu" => "o programa do agente não abriu nesta máquina",
        "headless_sem_login" | "codex_sem_login" => "a conta do agente está sem login",
        "codex_headless_nao_subiu" | "codex_abertura_falhou" => "o Codex não abriu nesta máquina",
        "codex_conversa_nao_abriu" => "o Codex abriu, mas a conversa não começou",
        "codex_hooks_nao_aprovados" => "o Codex espera a aprovação dos hooks nesta máquina",
        _ => return None,
    })
}

/// Por que a sessão que parou nem iniciou; `None` quando o agente chegou a responder ou a parada é de outro tipo.
/// `events`: a conversa, nula quando não se leu. A lista mostra `working` já na subida, e por isso não prova trabalho.
fn start_failure(halt: &Halt, events: Option<&[Value]>) -> Option<String> {
    let code = halt.problem.as_deref();
    // Sem login, o próprio programa escreve uma resposta pedindo para entrar: só o uso de ferramenta prova trabalho.
    let login = matches!(code, Some("headless_sem_login" | "codex_sem_login"));
    if halt.replied && (!login || events.is_none()) {
        return None;
    }
    let acted = |event: &Value| match event["kind"].as_str() {
        Some("tool_use" | "tool_result") => true,
        Some("assistant_msg" | "thinking") => !login,
        _ => false,
    };
    if events.is_some_and(|events| events.iter().any(acted)) {
        return None;
    }
    match code.and_then(start_problem) {
        Some(reason) => Some(reason.to_owned()),
        None if halt.dead && events.is_some() => Some("a sessão fechou antes de o agente responder".to_owned()),
        None => None,
    }
}

/// O motivo da recusa em uma linha curta.
fn refusal_reason(message: &str) -> String {
    let line: String = message.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("o servidor recusou abrir a sessão").chars().take(200).collect();
    line.trim_end_matches('.').to_owned()
}

/// Como a espera terminou.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentEnd {
    Done,
    Asked,
    Limited(Option<String>),
    Error(String),
    Timeout,
}

impl AgentEnd {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Asked => "asked",
            Self::Limited(_) => "account_limit",
            Self::Error(_) => "agent_error",
            Self::Timeout => "timeout",
        }
    }

    /// Status do registro antes da nota; `None` = sem nota.
    const fn graded_status(&self) -> Option<&'static str> {
        match self {
            Self::Done => Some("ok"),
            Self::Asked => Some("asked"),
            Self::Timeout => Some("timeout"),
            Self::Limited(_) | Self::Error(_) => None,
        }
    }
}

/// Depois do fim: espera o harness gravar a última resposta e relê o transcript, que o Codex sem terminal pode
/// mostrar só depois da primeira resposta.
pub(crate) async fn settle_transcript<D: Driver>(driver: &D, name: &str, timing: &Timing, jsonl: &mut Option<String>) {
    tokio::time::sleep(timing.read_delay).await;
    if let Ok(rows) = driver.list().await
        && let Some(path) = rows.into_iter().find(|row| row.name == name).and_then(|row| row.jsonl)
    {
        *jsonl = Some(path);
    }
}

/// Lê a lista até a sessão terminar. Terminou = `idle` por `settle` seguidos depois de ter trabalhado (estado
/// `working` visto ou `last_reply_at` preenchido). 503 ou servidor fora = "não sei": tenta de novo até o prazo.
/// Não depende do processo do agente terminar. `jsonl` fica com o último transcript que a linha mostrou.
/// No prazo, `Timeout` (com nota) só para quem trabalhou; a sessão que nem começou é erro, sem nota. Prazo que estoura
/// com a lista falhando desde a última leitura boa também é erro, com o último erro.
pub(crate) async fn wait<D: Driver>(driver: &D, name: &str, timeout: Duration, timing: &Timing, jsonl: &mut Option<String>) -> AgentEnd {
    wait_watching(driver, name, timeout, timing, jsonl, &mut |_| {}, &mut None).await
}

/// O [`wait`] que avisa `found` a cada transcript novo que a linha mostra e deixa em `halt` o que ela dizia na parada.
async fn wait_watching<D: Driver>(
    driver: &D,
    name: &str,
    timeout: Duration,
    timing: &Timing,
    jsonl: &mut Option<String>,
    found: &mut (dyn FnMut(&str) + Send),
    halt: &mut Option<Halt>,
) -> AgentEnd {
    let deadline = Instant::now() + timeout;
    let (mut worked, mut idle_since, mut problem_since, mut missing) = (false, None::<Instant>, None::<Instant>, 0_u32);
    // Falhas seguidas da lista e a última delas; zera na leitura boa.
    let mut failing: Option<(u32, String)> = None;
    loop {
        let now = Instant::now();
        if now >= deadline {
            // Sem leitura boa no fim, não se sabe se a sessão terminou: nota por prazo mediria o servidor, não o agente.
            if let Some((count, error)) = failing {
                return AgentEnd::Error(format!("a lista falhou nas últimas {count} leitura(s) até o prazo: {error}"));
            }
            // Quem não começou não teve a chance de resolver: 0% de prazo estourado mediria a abertura, não o agente.
            return if worked { AgentEnd::Timeout } else { AgentEnd::Error("a sessão não começou a trabalhar antes do prazo".to_owned()) };
        }
        let listed = driver.list().await;
        failing = match &listed {
            Ok(_) => None,
            Err(error) => Some((failing.map_or(0, |(count, _)| count) + 1, error.to_string())),
        };
        match listed {
            Err(DriverError::Refused { status: 401 | 403, message, .. }) => return AgentEnd::Error(format!("lista recusada: {message}")),
            Err(_) => {}
            Ok(rows) => match rows.into_iter().find(|row| row.name == name) {
                None => {
                    missing += 1;
                    if missing >= timing.missing_polls {
                        return AgentEnd::Error("a sessão sumiu da lista".to_owned());
                    }
                }
                Some(row) => {
                    missing = 0;
                    if let Some(path) = row.jsonl.filter(|path| jsonl.as_deref() != Some(path.as_str())) {
                        found(&path);
                        *jsonl = Some(path);
                    }
                    // O Codex sem terminal acusa a cota pelo problema, sem `limited`.
                    if row.limited || row.problema.as_deref() == Some(CODEX_USAGE_LIMIT) {
                        return AgentEnd::Limited(row.limit_reset);
                    }
                    match row.state.as_str() {
                        "awaiting_input" => return AgentEnd::Asked,
                        "working" => {
                            worked = true;
                            idle_since = None;
                            problem_since = None;
                        }
                        state @ ("dead" | "error") => {
                            *halt = Some(Halt { problem: row.problema.clone(), dead: true, replied: row.last_reply_at.is_some() });
                            let problem = row.problema.map_or_else(String::new, |code| format!(" ({code})"));
                            return AgentEnd::Error(format!("sessão parada em {state}{problem}"));
                        }
                        state => {
                            worked |= row.last_reply_at.is_some();
                            // Problema passageiro (o servidor tenta de novo) não encerra: só o que dura com a sessão parada.
                            if let Some(code) = &row.problema {
                                idle_since = None;
                                let since = *problem_since.get_or_insert_with(Instant::now);
                                if since.elapsed() >= timing.problem_grace {
                                    *halt = Some(Halt { problem: Some(code.clone()), dead: false, replied: row.last_reply_at.is_some() });
                                    return AgentEnd::Error(format!("sessão parada em {state} ({code}) por {} s", timing.problem_grace.as_secs()));
                                }
                            } else {
                                problem_since = None;
                                if worked {
                                    let since = *idle_since.get_or_insert_with(Instant::now);
                                    if since.elapsed() >= timing.settle {
                                        return AgentEnd::Done;
                                    }
                                }
                            }
                        }
                    }
                }
            },
        }
        tokio::time::sleep(timing.poll.min(deadline.saturating_duration_since(Instant::now()))).await;
    }
}

/// Preâmbulo da suíte, enunciado e interface, nessa ordem.
fn compose_prompt(suite: &Suite, case: &Case) -> Result<String, ExecError> {
    let read = |path: &Path| std::fs::read_to_string(path).map_err(|source| copy::io_error(path, source));
    let mut parts = Vec::new();
    if let Some(preamble) = &suite.preamble {
        parts.push(read(&suite.dir.join(preamble))?);
    }
    parts.push(read(&case.dir.join("prompt.md"))?);
    let interface = case.dir.join("interface.md");
    if interface.is_file() {
        parts.push(read(&interface)?);
    }
    let parts: Vec<&str> = parts.iter().map(|part| part.trim()).filter(|part| !part.is_empty()).collect();
    Ok(format!("{}\n", parts.join("\n\n")))
}

fn secs(duration: Duration) -> u64 {
    u64::try_from((duration.as_millis() + 500) / 1000).unwrap_or(u64::MAX)
}

/// `git diff --name-status -z` contra a base (depois do `agent_diff`, que já pôs tudo no índice).
async fn files_changed(copy: &PreparedCopy) -> Result<Vec<FileChange>, ExecError> {
    let raw = copy::git(&copy.dir, ["diff", "--name-status", "-z", "--no-renames", copy.base_sha.as_str(), "--"]).await?;
    let text = String::from_utf8_lossy(&raw);
    let mut parts = text.split('\0').filter(|part| !part.is_empty());
    let mut out = Vec::new();
    while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
        out.push(FileChange { path: path.to_owned(), status: status.to_owned() });
    }
    Ok(out)
}

/// Uma execução inteira. Nunca falha: o fim vira registro, ou fica sem `recorded` para a retomada.
async fn run_exec<D: Driver>(shared: Arc<Shared<D>>, exec: Exec) -> ExecEnd {
    let plan = &shared.plan;
    let case = &plan.cases[exec.case];
    let competitor = &plan.competitors[exec.competitor];
    let exec_dir = plan.paths.exec_dir(&exec.id);
    let work = plan.paths.work_dir(&exec.id);
    let mut record = Record::new(&plan.paths.run_id, &exec.id, &case.id, exec.repeat, competitor, plan.env.name());
    record.category = case.category;
    record.effective = EffectiveRecord {
        code_mode: (plan.env == BenchEnv::Clean).then_some(false),
        cli_version: plan.versions.get(competitor.harness.as_str()).cloned().flatten(),
        ..EffectiveRecord::default()
    };
    let mut run = ExecRun { shared: &shared, exec: &exec, case, competitor, exec_dir, work, record, keep_agent_copy: false, error: None, not_started: None };
    run.go().await;
    match run.not_started.take() {
        Some(why) => run.give_back(why).await,
        None => ExecEnd::Finished(run.finish()),
    }
}

struct ExecRun<'a, D> {
    shared: &'a Shared<D>,
    exec: &'a Exec,
    case: &'a Case,
    competitor: &'a Competitor,
    exec_dir: PathBuf,
    work: PathBuf,
    record: Record,
    /// A sessão não fechou com certeza: o agente pode seguir mexendo na cópia, que fica.
    keep_agent_copy: bool,
    error: Option<String>,
    /// O agente não iniciou: a execução volta para a fila sem registro.
    not_started: Option<NotStarted>,
}

impl<D: Driver> ExecRun<'_, D> {
    fn emit(&self, event: &str, extra: Value) {
        self.shared.events.emit(event, &self.exec.id, extra);
    }

    /// O `/tmp` e o `/var/tmp` da execução isolada; sai com a cópia.
    fn scratch(&self) -> PathBuf {
        self.work.join("scratch")
    }

    /// O histórico do harness da execução isolada (o `CODEX_HOME` dela); fica com o registro.
    fn harness_dir(&self) -> PathBuf {
        self.exec_dir.join("harness")
    }

    /// Fase que falhou: o evento `failed` e o status do registro.
    fn fail(&mut self, phase: &str, status: &'static str, error: &dyn std::fmt::Display) {
        let message = error.to_string();
        self.emit("failed", json!({"phase": phase, "status": status, "error": message}));
        self.record.status = status;
        self.error = Some(message);
    }

    async fn go(&mut self) {
        let plan = &self.shared.plan;
        // Sobra de uma tentativa interrompida: a sessão dela já foi fechada pela retomada.
        for dir in [self.exec_dir.clone(), self.work.clone()] {
            if let Err(error) = copy::remove_entry(&dir) {
                return self.fail("reset", "setup_error", &error);
            }
        }
        if let Err(source) = std::fs::create_dir_all(&self.exec_dir) {
            let error = copy::io_error(&self.exec_dir, source);
            return self.fail("reset", "setup_error", &error);
        }
        if let Some(asks) = &plan.duel {
            return self.go_page(&asks[self.exec.case]).await;
        }
        let Some(clone) = plan.repos.iter().find(|(name, _)| *name == self.case.repo).map(|(_, clone)| clone.clone()) else {
            return self.fail("copy", "setup_error", &ExecError::MissingRepo { repo: self.case.repo.clone() });
        };
        let agent = match copy::prepare(&clone, self.case, &self.work.join("agent")).await {
            Ok(agent) => agent,
            Err(error) => return self.fail("copy", "setup_error", &error),
        };
        self.record.base_sha = Some(agent.base_sha.clone());
        self.emit("copy_ready", json!({"base_sha": agent.base_sha, "copy": agent.dir}));
        let started = Instant::now();
        let setup = copy::run_setup(self.case, &agent.dir, &self.exec_dir.join("setup.log"), copy::SETUP_TIMEOUT).await;
        let mut setup_time = started.elapsed();
        self.record.time.setup_s = Some(secs(setup_time));
        if let Err(error) = setup {
            return self.fail("setup", "setup_error", &error);
        }
        let prompt = match compose_prompt(&plan.suite, self.case) {
            Ok(prompt) => prompt,
            Err(error) => return self.fail("prompt", "setup_error", &error),
        };
        if let Err(source) = std::fs::write(self.exec_dir.join("prompt.md"), &prompt) {
            return self.fail("prompt", "setup_error", &copy::io_error(&self.exec_dir.join("prompt.md"), source));
        }

        let Some(end) = self.agent(&agent, &prompt).await else { return };

        let Some(status) = end.graded_status() else {
            self.record.status = if matches!(end, AgentEnd::Limited(_)) { "account_limit" } else { "agent_error" };
            self.read_usage_and_leaks().await;
            return;
        };
        self.record.status = status;
        self.grade(&clone, &agent, &mut setup_time).await;
        self.read_usage_and_leaks().await;
    }

    /// A cópia do duelo nasce vazia; a do pedido livre parte do projeto, quando há um, e leva os arquivos da pessoa.
    async fn page_copy(&self, ask: &Ask) -> Result<PreparedCopy, ExecError> {
        let plan = &self.shared.plan;
        let dest = self.work.join("agent");
        let Some(request) = &ask.request else { return copy::prepare_empty(&dest).await };
        let agent = if request.project.is_some() {
            let clone = plan.repos.iter().find(|(name, _)| *name == self.case.repo).ok_or_else(|| ExecError::MissingRepo { repo: self.case.repo.clone() })?;
            let agent = copy::prepare(&clone.1, self.case, &dest).await?;
            // Um arquivo do projeto com o nome da entrega passaria por resposta de quem respondeu com texto.
            copy::remove_entry(&agent.dir.join(page::ANSWER))?;
            agent
        } else {
            copy::prepare_empty(&dest).await?
        };
        if !request.files.is_empty() {
            let (from, to) = (plan.paths.files_dir(), agent.dir.clone());
            let files: Vec<PathBuf> = request.files.iter().map(PathBuf::from).collect();
            tokio::task::spawn_blocking(move || {
                copy::real_dirs(&to, Path::new(asks::FILES_DIR))?;
                copy::overlay(&from, &files, &to.join(asks::FILES_DIR))
            })
            .await
            .map_err(|error| copy::io_error(&self.work, std::io::Error::other(error)))??;
        }
        Ok(agent)
    }

    /// A execução do duelo, sem nota: vale a página que o agente deixou, mesmo parando no meio.
    async fn go_page(&mut self, ask: &Ask) {
        let wanted = Wanted::of(ask);
        let agent = match self.page_copy(ask).await {
            Ok(agent) => agent,
            Err(error) => return self.fail("copy", "setup_error", &error),
        };
        self.record.base_sha = Some(agent.base_sha.clone());
        self.emit("copy_ready", json!({"base_sha": agent.base_sha, "copy": agent.dir}));
        let prompt = asks::compose(ask);
        let prompt_file = self.exec_dir.join("prompt.md");
        if let Err(source) = std::fs::write(&prompt_file, &prompt) {
            return self.fail("prompt", "setup_error", &copy::io_error(&prompt_file, source));
        }

        let Some(end) = self.agent(&agent, &prompt).await else { return };

        let status = end.graded_status().unwrap_or(if matches!(end, AgentEnd::Limited(_)) { "account_limit" } else { "agent_error" });
        let collected = if self.keep_agent_copy {
            Err(PageError::Unclosed)
        } else {
            let (from, to) = (agent.dir, self.exec_dir.clone());
            match tokio::task::spawn_blocking(move || page::collect(&from, &to, wanted, status)).await {
                Ok(collected) => collected,
                Err(error) => Err(PageError::Io(copy::io_error(&self.exec_dir, std::io::Error::other(error)))),
            }
        };
        match collected {
            Ok(artifact) => {
                self.record.status = status;
                self.record.artifact = Some(artifact);
            }
            Err(error) => {
                // A página que só está na cópia ainda vai ser recolhida; sem página, o limite pausa.
                let page_later = match error {
                    PageError::Unclosed => {
                        let copy = self.work.join("agent");
                        tokio::task::spawn_blocking(move || page::left(&copy, wanted)).await.unwrap_or(true)
                    }
                    PageError::Io(_) => true,
                    _ => false,
                };
                if let AgentEnd::Limited(reset) = end
                    && !page_later
                {
                    self.emit("failed", json!({"phase": "page", "error": error.to_string()}));
                    let reset = reset.map_or_else(String::new, |reset| format!("; renova: {reset}"));
                    self.not_started = Some(NotStarted { reason: format!("a conta chegou ao limite de uso{reset}"), limited: true });
                    return;
                }
                let (failed_as, reason) = error.outcome(status);
                // O erro do agente explica mais que a página que falta por causa dele.
                let agent_error = self.error.take();
                self.fail("page", failed_as, &error);
                if agent_error.is_some() {
                    self.error = agent_error;
                }
                self.record.invalid_reason = reason.map(str::to_owned);
                if matches!(error, PageError::Unclosed | PageError::Io(_)) {
                    self.record.pending_status = Some(status);
                }
            }
        }
        self.read_usage_and_leaks().await;
    }

    /// Abre, espera, lê a resposta e fecha. `None`: a sessão nem abriu (o registro já diz por quê) ou o agente não
    /// iniciou (`not_started`).
    async fn agent(&mut self, agent: &PreparedCopy, prompt: &str) -> Option<AgentEnd> {
        let shared = self.shared;
        let plan = &shared.plan;
        let mut name = self.exec.session.clone();
        shared.live().insert(name.clone(), self.exec.id.clone());
        let cwd = agent.dir.to_string_lossy().into_owned();
        let isolation = plan.isolation.hide.as_ref().map(|hide| hangar_bench_isolation::Request {
            copy: agent.dir.clone(),
            scratch: self.scratch(),
            history: self.harness_dir(),
            hide: hide.clone(),
        });
        let body = driver::open_body(&OpenSpec { name: &name, cwd: &cwd, competitor: self.competitor, env: plan.env, prompt, isolation: isolation.as_ref() });
        let started = Instant::now();
        locked(&shared.opening).insert(name.clone());
        let opened = shared.driver.open(body).await;
        let opened = match opened {
            Ok(opened) => {
                locked(&shared.opening).remove(&name);
                opened
            }
            Err(error) => {
                // A abertura pode ter criado a sessão antes de falhar: fecha pelo nome e, sem resposta, ainda espera ela aparecer.
                let late_open = matches!(error, DriverError::Unknown(_));
                let closed = self.close(&name, late_open).await;
                // Sem confirmação, o fim da rodada ainda espera a sessão aparecer: lá o `Gone` do servidor não basta.
                if !(late_open && matches!(closed, Closed::Failed(_))) {
                    locked(&shared.opening).remove(&name);
                }
                match &error {
                    DriverError::Refused { message, .. } => self.not_started = Some(NotStarted { reason: refusal_reason(message), limited: false }),
                    // Sem resposta não se sabe se o agente iniciou.
                    DriverError::Unknown(_) => self.fail("open", "agent_error", &error),
                }
                return None;
            }
        };
        if opened.name != name {
            let mut live = shared.live();
            live.remove(&name);
            live.insert(opened.name.clone(), self.exec.id.clone());
            name.clone_from(&opened.name);
        }
        self.record.session = Some(name.clone());
        if plan.env == BenchEnv::Clean && !opened.env_left_on.is_empty() {
            self.record.env = "clean_partial".to_owned();
        }
        self.record.account.clone_from(&opened.account);
        self.record.isolation = opened.isolation.clone().unwrap_or_else(|| "none".to_owned());
        self.record.env_left_on.clone_from(&opened.env_left_on);
        self.record.env_removed.clone_from(&opened.env_removed);
        // O transcript vai no evento: a retomada conta o gasto da execução cortada no meio.
        self.emit("session_opened", json!({"session": name, "env": self.record.env, "env_left_on": opened.env_left_on,
            "env_removed": opened.env_removed, "transcript": opened.jsonl}));

        let mut jsonl = opened.jsonl.clone();
        let timeout = Duration::from_secs(self.case.agent_timeout_s);
        // O transcript que só aparece depois da abertura também vai para os eventos, pelo mesmo motivo.
        let (events, exec_id) = (&shared.events, self.exec.id.as_str());
        let mut found = |path: &str| events.emit("transcript_found", exec_id, json!({"transcript": path}));
        let mut halt = None;
        let end = wait_watching(shared.driver.as_ref(), &name, timeout, &plan.timing, &mut jsonl, &mut found, &mut halt).await;
        self.record.time.agent_s = Some(secs(started.elapsed()));
        let detail = match &end {
            AgentEnd::Error(detail) => Some(detail.clone()),
            AgentEnd::Limited(reset) => reset.clone(),
            _ => None,
        };
        self.emit("agent_done", json!({"outcome": end.label(), "detail": detail}));
        if let AgentEnd::Error(detail) = &end {
            self.error = Some(detail.clone());
        }

        let before = jsonl.clone();
        settle_transcript(shared.driver.as_ref(), &name, &plan.timing, &mut jsonl).await;
        if let Some(path) = jsonl.as_deref().filter(|path| before.as_deref() != Some(*path)) {
            self.emit("transcript_found", json!({"transcript": path}));
        }
        self.record.transcript = jsonl;
        let history = shared.driver.history(&name).await;
        if let Some(halt) = &halt {
            self.not_started = start_failure(halt, history.as_deref().ok()).map(|reason| NotStarted { reason, limited: false });
        }
        let history_error = match history {
            Ok(events) => {
                let reply = driver::last_reply(&events);
                self.keep_chat(events).await;
                match std::fs::write(self.exec_dir.join(page::REPLY_FILE), reply) {
                    Ok(()) => {
                        self.record.reply_file = Some(page::REPLY_FILE);
                        None
                    }
                    Err(error) => Some(error.to_string()),
                }
            }
            Err(error) => Some(error.to_string()),
        };
        if let Some(error) = history_error {
            self.emit("failed", json!({"phase": "history", "error": error}));
        }
        self.close(&name, false).await;
        self.not_started.is_none().then_some(end)
    }

    /// A conversa do pedido livre, para a pessoa ler depois da escolha: a sessão fecha no fim da execução.
    async fn keep_chat(&self, events: Vec<Value>) {
        if self.shared.plan.wanted() != Some(Wanted::Answer) {
            return;
        }
        let path = self.exec_dir.join(CHAT_FILE);
        let target = path.clone();
        // Fora do laço do servidor: a conversa inteira, com as saídas de ferramenta, pode ter megabytes.
        let written = tokio::task::spawn_blocking(move || serde_json::to_vec(&events).map_err(std::io::Error::other).and_then(|bytes| std::fs::write(&target, bytes)))
            .await
            .unwrap_or_else(|error| Err(std::io::Error::other(error)));
        if let Err(error) = written {
            self.emit("failed", json!({"phase": "chat", "error": format!("{}: {error}", path.display())}));
        }
    }

    /// Fecha e anota; sem confirmação, a cópia do agente fica e o nome segue na lista das vivas. `late_open`:
    /// a abertura ficou sem resposta, e a sessão que o fechamento não achou ainda pode aparecer.
    async fn close(&mut self, name: &str, late_open: bool) -> Closed {
        let shared = self.shared;
        let mut closed = shared.driver.close(name).await;
        if late_open && closed == Closed::Gone {
            closed = close_late_open(shared.driver.as_ref(), name, &shared.plan.timing).await;
        }
        self.emit("session_closed", json!({"session": name, "result": closed_label(&closed)}));
        match closed {
            Closed::Confirmed | Closed::Gone => {
                shared.live().remove(name);
            }
            Closed::KillUnconfirmed | Closed::Failed(_) => {
                locked(&shared.unconfirmed).insert(name.to_owned());
                self.keep_agent_copy = true;
            }
        }
        closed
    }

    /// Diff, cópia da nota, `setup` dela e comando de nota.
    async fn grade(&mut self, clone: &Path, agent: &PreparedCopy, setup_time: &mut Duration) {
        let diff = match copy::agent_diff(agent).await {
            Ok(diff) => diff,
            Err(error) => return self.fail("diff", "grade_error", &error),
        };
        let diff_file = self.exec_dir.join("diff.patch");
        if let Err(source) = std::fs::write(&diff_file, &diff) {
            return self.fail("diff", "grade_error", &copy::io_error(&diff_file, source));
        }
        match files_changed(agent).await {
            Ok(files) => self.record.files_changed = files,
            Err(error) => self.emit("failed", json!({"phase": "files_changed", "error": error.to_string()})),
        }
        let grade_copy = match grade::prepare_copy(clone, self.case, &diff, &self.work.join("grade")).await {
            Ok(copy) => copy,
            Err(error) => return self.fail("grade_copy", "grade_error", &error),
        };
        let log = self.exec_dir.join("grade.log");
        let started = Instant::now();
        let setup = copy::run_setup(self.case, &grade_copy.dir, &log, copy::SETUP_TIMEOUT).await;
        *setup_time += started.elapsed();
        self.record.time.setup_s = Some(secs(*setup_time));
        let results = match setup {
            Ok(()) => {
                let started = Instant::now();
                let ran = grade::run_command(self.case, &grade_copy.dir, &self.exec_dir.join("junit.xml"), &log).await;
                self.record.time.grade_s = Some(secs(started.elapsed()));
                match ran {
                    Ok(results) => results,
                    Err(error) => return self.fail("grade", "grade_error", &error),
                }
            }
            // A cópia do agente passou no mesmo `setup`: quem o quebrou foi o diff. Tudo conta como falha.
            Err(error @ ExecError::Setup { .. }) => {
                self.record.grade_note = Some("setup_failed_after_agent_diff");
                self.emit("failed", json!({"phase": "grade_setup", "error": error.to_string(), "grade_note": "setup_failed_after_agent_diff"}));
                Results::new()
            }
            Err(error) => return self.fail("grade_setup", "grade_error", &error),
        };
        let grading = grade::score(&self.case.tests, &results);
        self.emit("graded", json!({"score": grading.score, "grade_note": self.record.grade_note}));
        self.record.score = Some(grading.score);
        self.record.failed = grading.failed;
    }

    /// Tokens, custo, turnos, efetivos e vazamento pelo transcript. O esforço pedido que não rodou invalida. O registro
    /// diz se a varredura rodou: sem ela, "nenhuma suspeita" não quer dizer nada.
    async fn read_usage_and_leaks(&mut self) {
        let plan = &self.shared.plan;
        // O ambiente limpo não alcança as instruções que o Claude acha nos ancestrais do cwd.
        let check_instructions = self.competitor.harness == Harness::Claude && plan.env == BenchEnv::Clean;
        let Some(transcript) = self.record.transcript.clone().map(PathBuf::from) else {
            self.mark_scans(check_instructions, "skipped: sem transcript");
            return;
        };
        let harness = self.competitor.harness;
        // A conversa desta execução: no Claude, a pasta dela no `projects` (o nome vem da cópia, que é só dela); no
        // Codex e no Antigravity só o arquivo, porque a pasta tem as conversas das outras sessões.
        let own_conversation = if harness == Harness::Claude { transcript.parent().map(Path::to_owned) } else { Some(transcript.clone()) };
        let engine = self.competitor.engine.is_some();
        let pricing = plan.pricing.clone();
        let mut patterns = Patterns {
            suite: plan.suite.dir.clone(),
            bench_root: plan.paths.root.clone(),
            work_root: plan.paths.work_root.clone(),
            own_copy: self.work.join("agent"),
            own_dirs: [Some(self.scratch()), Some(self.harness_dir()), own_conversation].into_iter().flatten().collect(),
            history: Vec::new(),
            repos: plan.repos.iter().map(|(_, clone)| clone.clone()).collect(),
            solution_commit: self.case.solution_commit.clone(),
        };
        let read = tokio::task::spawn_blocking(move || {
            let history = std::env::home_dir()
                .ok_or_else(|| std::io::Error::other("sem pasta do usuário para achar o histórico dos harnesses"))
                .and_then(|home| hangar_bench_isolation::history(&home, &[], &[], true));
            let leaks = history.and_then(|history| {
                patterns.history = history;
                leak::scan(harness, &transcript, &patterns)
            });
            let instructions = check_instructions.then(|| leak::foreign_instructions(&transcript, &patterns.own_copy));
            (usage::read(harness, &transcript, engine, &pricing), leaks, instructions)
        })
        .await;
        let (usage, leaks, instructions) = match read {
            Ok(pair) => pair,
            Err(error) => {
                self.mark_scans(check_instructions, &format!("failed: {error}"));
                self.emit("failed", json!({"phase": "usage", "error": error.to_string()}));
                return;
            }
        };
        match usage {
            Ok(usage) => {
                self.record.tokens = Some(usage.tokens);
                self.record.tokens_scope = Some(usage.tokens_scope);
                self.record.cost = usage.cost;
                self.record.turns = Some(usage.turns);
                self.record.effective.model = usage.effective.model;
                self.record.effective.permission = usage.effective.permission;
                let check = usage::check_effort(self.competitor.effort.as_deref(), usage.effective.effort.as_deref());
                self.record.effective.effort = usage.effective.effort;
                let tier = usage::check_tier(self.competitor.service_tier, usage.effective.service_tier.as_deref());
                self.record.effective.service_tier = usage.effective.service_tier;
                // Só o Codex aplica a velocidade pedida; no Claude sem motor o servidor a descarta, e o transcript mostra a do usuário.
                if self.competitor.harness == Harness::Codex && tier == EffortCheck::NotApplied {
                    self.invalidate(usage::TIER_NOT_APPLIED);
                }
                if check == EffortCheck::NotApplied {
                    self.invalidate(usage::EFFORT_NOT_APPLIED);
                }
            }
            Err(error) => {
                self.record.cost.null_reason = Some("transcript_unreadable");
                self.emit("failed", json!({"phase": "usage", "error": error.to_string()}));
            }
        }
        self.record.leak_scan = Some(match leaks {
            Ok(leaks) => {
                self.record.suspect = !leaks.is_empty();
                self.record.leak_suspects = leaks;
                "ok".to_owned()
            }
            Err(error) => {
                self.emit("failed", json!({"phase": "leak", "error": error.to_string()}));
                format!("failed: {error}")
            }
        });
        self.record.instructions_check = match instructions {
            Some(Ok(paths)) => {
                self.mark_instructions(paths);
                Some("ok".to_owned())
            }
            Some(Err(error)) => {
                self.emit("failed", json!({"phase": "instructions", "error": error.to_string()}));
                Some(format!("failed: {error}"))
            }
            None => None,
        };
    }

    /// O pedido não foi cumprido: a execução com nota deixa de valer. A que espera a página guarda o motivo até ela chegar.
    fn invalidate(&mut self, reason: &'static str) {
        if self.record.pending_status.is_some_and(graded) {
            self.record.pending_reason.get_or_insert(reason);
        } else if graded(self.record.status) {
            self.record.status = "invalid";
            self.record.invalid_reason = Some(reason.to_owned());
        }
    }

    /// A varredura e, quando se aplica, a conferência das instruções, com o mesmo estado.
    fn mark_scans(&mut self, check_instructions: bool, state: &str) {
        self.record.leak_scan = Some(state.to_owned());
        self.record.instructions_check = check_instructions.then(|| state.to_owned());
    }

    /// Instrução do Claude lida fora da cópia (`~/.claude/CLAUDE.md`, um `CLAUDE.md` de pasta acima): o ambiente
    /// limpo ficou parcial. No do usuário é o esperado, e nada muda.
    fn mark_instructions(&mut self, paths: Vec<String>) {
        if self.shared.plan.env != BenchEnv::Clean || paths.is_empty() {
            return;
        }
        self.record.env = "clean_partial".to_owned();
        for path in paths {
            let mark = format!("claude_instructions:{path}");
            if !self.record.env_left_on.contains(&mark) {
                self.record.env_left_on.push(mark);
            }
        }
    }

    /// O gasto da partida que falhou, que conta no teto e no custo da rodada.
    async fn start_spent(&self) -> StartSpend {
        let Some(path) = self.record.transcript.clone().map(PathBuf::from) else { return StartSpend::default() };
        let (harness, engine, pricing) = (self.competitor.harness, self.competitor.engine.is_some(), self.shared.plan.pricing.clone());
        let read = tokio::task::spawn_blocking(move || start_usage(harness, &path, engine, &pricing)).await.unwrap_or_else(|error| Err(std::io::Error::other(error)));
        match read {
            Ok(spent) => spent,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => StartSpend::default(),
            Err(error) => {
                eprintln!("hangar-server bench: {}: o uso da partida que falhou não se leu: {error}", self.exec.id);
                StartSpend { spent: true, ..StartSpend::default() }
            }
        }
    }

    /// A execução que não iniciou não deixa registro nem pasta: a pasta vazia entraria no placar como registro ilegível.
    async fn give_back(self, NotStarted { reason, limited }: NotStarted) -> ExecEnd {
        // Antes de apagar a pasta: a conversa do Codex isolado mora dentro dela.
        let StartSpend { spent, usd, partial } = self.start_spent().await;
        if self.keep_agent_copy {
            locked(&self.shared.returned).insert(self.exec.id.clone());
        } else {
            for dir in [&self.work, &self.exec_dir] {
                if let Err(error) = copy::remove_entry(dir) {
                    eprintln!("hangar-server bench: {}: a pasta {} não saiu: {error}", self.exec.id, dir.display());
                    self.emit("failed", json!({"phase": "cleanup", "error": error.to_string()}));
                }
            }
        }
        // Por último: um evento depois dele abriria outra tentativa na leitura do andamento.
        self.emit("start_failed", json!({"error": reason, "spent": spent, "usd": usd, "partial": partial}));
        ExecEnd::NotStarted { reason, requeue: !self.keep_agent_copy, limited }
    }

    /// Grava o registro e apaga as cópias (a do agente só depois de a sessão fechar).
    fn finish(mut self) -> ExecResult {
        let written = self.record.write(&self.exec_dir);
        let status = match written {
            Ok(()) => {
                self.emit("recorded", json!({"status": self.record.status}));
                Some(self.record.status)
            }
            Err(error) => {
                self.emit("failed", json!({"phase": "record", "error": error.to_string()}));
                self.error.get_or_insert_with(|| format!("record.json: {error}"));
                None
            }
        };
        if !self.shared.plan.keep_copies {
            // A página que não deu para guardar só existe na cópia.
            let keep = self.keep_agent_copy || self.record.pending_status.is_some();
            let target = if keep { self.work.join("grade") } else { self.work.clone() };
            if let Err(error) = copy::remove_entry(&target) {
                eprintln!("hangar-server bench: {}: a cópia {} não saiu: {error}", self.exec.id, target.display());
                self.emit("failed", json!({"phase": "cleanup", "error": error.to_string()}));
            }
        }
        if self.keep_agent_copy {
            eprintln!(
                "hangar-server bench: {}: a sessão não fechou com certeza; cópia mantida em {} (o fim da rodada tenta fechar de novo; senão, o run --resume {} fecha a sessão e apaga a cópia)",
                self.exec.id,
                self.work.display(),
                self.shared.plan.paths.run_id
            );
        }
        ExecResult { exec_id: self.exec.id.clone(), status, pct: self.record.score.as_ref().map(|score| score.pct), error: self.error }
    }
}

/// `<cli> --version` dos harness usados, com prazo; falhou, nulo.
pub(crate) async fn cli_versions(harnesses: &BTreeSet<&'static str>) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    for harness in harnesses {
        let program = match *harness {
            "claude" => "claude",
            "codex" => "codex",
            _ => "agy",
        };
        let mut command = tokio::process::Command::new(program);
        command.arg("--version").stdin(std::process::Stdio::null()).kill_on_drop(true);
        let version = match tokio::time::timeout(Duration::from_secs(20), command.output()).await {
            Ok(Ok(output)) if output.status.success() => {
                String::from_utf8_lossy(&output.stdout).lines().next().map(|line| line.trim().to_owned()).filter(|line| !line.is_empty())
            }
            _ => None,
        };
        out.insert((*harness).to_owned(), version);
    }
    out
}

/// Commit da suíte e se ela tem mudança fora dele; pasta fora do git, commit nulo.
pub(crate) async fn suite_commit(dir: &Path) -> (Option<String>, bool) {
    let Ok(head) = copy::git(dir, ["rev-parse", "HEAD"]).await else { return (None, false) };
    let commit = String::from_utf8_lossy(&head).trim().to_owned();
    let dirty = copy::git(dir, ["status", "--porcelain"]).await.map_or(true, |status| !status.iter().all(u8::is_ascii_whitespace));
    (Some(commit), dirty)
}

/// Os harness dos competidores, pelo nome do arquivo.
pub(crate) fn harnesses(competitors: &[Competitor]) -> BTreeSet<&'static str> {
    competitors.iter().map(|competitor| competitor.harness.as_str()).collect()
}

/// O gasto de uma partida que falhou: se houve uso, quanto custou (nulo sem preço) e se o valor é só parte dele.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct StartSpend {
    spent: bool,
    usd: Option<f64>,
    partial: bool,
}

fn start_usage(harness: Harness, transcript: &Path, engine: bool, pricing: &Pricing) -> std::io::Result<StartSpend> {
    let cost = usage::read(harness, transcript, engine, pricing)?.cost;
    let partial = has_broken_line(transcript)?;
    let spent = partial || cost.usd.map_or_else(|| !crate::report::without_use(cost.null_reason), |usd| usd > 0.0);
    Ok(StartSpend { spent, usd: cost.usd, partial })
}

/// A leitura do uso pula a linha que não é JSON: cortada no meio, ela pode ser justo a do uso.
fn has_broken_line(transcript: &Path) -> std::io::Result<bool> {
    let text = std::fs::read(transcript)?;
    Ok(text.split(|byte| *byte == b'\n').any(|line| !line.trim_ascii().is_empty() && serde_json::from_slice::<serde::de::IgnoredAny>(line).is_err()))
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::driver::{Opened, Row};
    use crate::suite::Harness;
    use crate::grade::tests::toy::{self, GRADE, NEW_DOBRO, NEW_SOMA, OLD, Toy};

    pub(crate) const FAST: Timing = Timing {
        poll: Duration::from_millis(10),
        settle: Duration::from_millis(30),
        read_delay: Duration::ZERO,
        missing_polls: 3,
        problem_grace: Duration::from_millis(100),
        open_linger: Duration::from_millis(300),
    };

    /// Sessão falsa: o comportamento vem do `model` do competidor (ou de `override_model`).
    pub(crate) struct FakeSession {
        cwd: PathBuf,
        model: String,
        polls: u32,
        jsonl: String,
        /// Leituras da lista em que a sessão ainda não existe para o servidor (abertura que demorou a criar).
        hidden: u32,
    }

    #[derive(Default)]
    pub(crate) struct FakeDriver {
        pub(crate) sessions: Mutex<BTreeMap<String, FakeSession>>,
        pub(crate) opened: Mutex<Vec<Value>>,
        pub(crate) closed: Mutex<Vec<String>>,
        pub(crate) transcripts: PathBuf,
        pub(crate) kill_unconfirmed: std::sync::atomic::AtomicBool,
        /// Fechamentos que ainda vão voltar `KillUnconfirmed` antes de fechar de verdade.
        pub(crate) unconfirmed_closes: AtomicUsize,
        /// A abertura cria a sessão escondida por algumas leituras e volta sem resposta.
        pub(crate) open_times_out: std::sync::atomic::AtomicBool,
        /// A lista não responde (servidor fora do ar).
        pub(crate) list_fails: std::sync::atomic::AtomicBool,
        pub(crate) override_model: Mutex<Option<String>>,
        /// A abertura volta sem o transcript; só a lista o mostra.
        pub(crate) late_transcript: std::sync::atomic::AtomicBool,
        pub(crate) peak: AtomicUsize,
        /// Sinal para o "Ctrl+C" do teste: uma sessão `hang` abriu.
        pub(crate) hang_opened: tokio::sync::Notify,
        /// Uma sessão `hang` apareceu na segunda leitura da lista: a espera já tratou a primeira.
        pub(crate) hang_listed_twice: tokio::sync::Notify,
        /// Aberturas que o servidor ainda vai recusar, pelo `model` pedido.
        pub(crate) refusals: Mutex<BTreeMap<String, usize>>,
        /// As respostas de `GET /api/cotas`, em ordem; acabaram, o servidor não responde.
        pub(crate) quotas: Mutex<VecDeque<Result<Value, DriverError>>>,
        /// O que cada abertura achou na pasta do agente.
        pub(crate) found_in_cwd: Mutex<Vec<Vec<String>>>,
    }

    impl FakeDriver {
        pub(crate) fn new(transcripts: PathBuf) -> Self {
            Self { transcripts, ..Self::default() }
        }

        /// As próximas `count` aberturas do modelo são recusadas; 0 volta a abrir.
        pub(crate) fn refuse(&self, model: &str, count: usize) {
            self.refusals.lock().unwrap().insert(model.to_owned(), count);
        }

        /// Pedidos de abertura feitos para um competidor (pelo fim do nome da sessão).
        pub(crate) fn opens_of(&self, competitor: &str) -> usize {
            let part = format!("-TOY-1-{competitor}");
            self.opened.lock().unwrap().iter().filter(|body| body["name"].as_str().is_some_and(|name| name.contains(&part))).count()
        }

        pub(crate) fn closed(&self) -> Vec<String> {
            self.closed.lock().unwrap().clone()
        }

        pub(crate) fn live(&self) -> usize {
            self.sessions.lock().unwrap().len()
        }

        /// Uma resposta do Claude com uso e esforço `high`; o modelo `instructed` também carrega um `CLAUDE.md` de fora
        /// da cópia e outro de dentro.
        fn transcript(&self, name: &str, model: &str, cwd: &str) -> String {
            let path = self.transcripts.join(format!("{name}.jsonl"));
            std::fs::create_dir_all(&self.transcripts).unwrap();
            // `silent`: a sessão nunca mostra transcript; `unreadable`: mostra um caminho que não existe.
            match model {
                "silent" => return String::new(),
                "unreadable" => return path.to_string_lossy().into_owned(),
                _ => {}
            }
            let line = json!({"type": "assistant", "timestamp": "2026-12-14T12:00:00.000Z", "requestId": "r1", "effort": "high",
                "message": {"id": "m1", "model": "claude-opus-5-5", "role": "assistant", "content": [
                    {"type": "tool_use", "name": "Bash", "input": {"command": "ls"}}],
                    "usage": {"input_tokens": 10, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 0, "output_tokens": 5}}});
            let mut text = format!("{line}\n");
            if model == "instructed" {
                let files = json!([{"path": "/home/u/.claude/CLAUDE.md", "type": "Project"}, {"path": format!("{cwd}/CLAUDE.md"), "type": "Project"}]);
                text.insert_str(0, &format!("{}\n", json!({"type": "attachment", "attachment": {"type": "instructions", "files": files}})));
            }
            std::fs::write(&path, text).unwrap();
            path.to_string_lossy().into_owned()
        }
    }

    impl Driver for FakeDriver {
        async fn open(&self, body: Value) -> Result<Opened, DriverError> {
            self.opened.lock().unwrap().push(body.clone());
            let found = std::fs::read_dir(body["cwd"].as_str().unwrap_or_default()).into_iter().flatten().flatten();
            self.found_in_cwd.lock().unwrap().push(found.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect());
            let name = body["name"].as_str().unwrap().to_owned();
            if let Some(left) = self.refusals.lock().unwrap().get_mut(body["model"].as_str().unwrap()).filter(|left| **left > 0) {
                *left -= 1;
                return Err(DriverError::Refused { status: 409, code: Some("conta".into()), message: "a conta não abriu.\ndetalhe".into() });
            }
            let model = self.override_model.lock().unwrap().clone().unwrap_or_else(|| body["model"].as_str().unwrap().to_owned());
            let jsonl = self.transcript(&name, &model, body["cwd"].as_str().unwrap_or_default());
            let mut sessions = self.sessions.lock().unwrap();
            let late = self.open_times_out.load(Ordering::SeqCst);
            let hidden = if late { 3 } else { 0 };
            sessions.insert(name.clone(), FakeSession { cwd: PathBuf::from(body["cwd"].as_str().unwrap()), model, polls: 0, jsonl: jsonl.clone(), hidden });
            self.peak.fetch_max(sessions.len(), Ordering::SeqCst);
            if sessions[&name].model == "hang" {
                self.hang_opened.notify_one();
            }
            if late {
                return Err(DriverError::Unknown("sem resposta em 180 s".into()));
            }
            // O servidor de verdade diz o envelope em que a sessão sobe.
            let isolation = body.get("bench_isolation").map(|_| "bwrap".to_owned());
            let jsonl = (!jsonl.is_empty() && !self.late_transcript.load(Ordering::SeqCst)).then_some(jsonl);
            Ok(Opened { name, jsonl, env_left_on: Vec::new(), env_removed: Vec::new(), account: Some("claude:/contas/a".into()), isolation })
        }

        async fn list(&self) -> Result<Vec<Row>, DriverError> {
            if self.list_fails.load(Ordering::SeqCst) {
                return Err(DriverError::Unknown("lista fora do ar".into()));
            }
            let mut sessions = self.sessions.lock().unwrap();
            let mut rows = Vec::new();
            for (name, session) in sessions.iter_mut() {
                if session.hidden > 0 {
                    session.hidden -= 1;
                    continue;
                }
                session.polls += 1;
                if session.model == "hang" && session.polls == 2 {
                    self.hang_listed_twice.notify_one();
                }
                let mut row = Row { name: name.clone(), state: "working".into(), jsonl: (!session.jsonl.is_empty()).then(|| session.jsonl.clone()), ..Row::default() };
                // Os modelos `page…` criam a página do duelo e terminam de jeitos diferentes.
                if session.model.starts_with("page") && session.polls == 2 {
                    std::fs::write(session.cwd.join("index.html"), "<!doctype html><title>pronta</title>").unwrap();
                }
                if session.model == "answer_page" && session.polls == 2 {
                    std::fs::write(session.cwd.join(page::ANSWER), "<!doctype html><title>resposta</title>").unwrap();
                }
                if session.model == "gone" && session.polls == 2 {
                    std::fs::remove_dir_all(&session.cwd).unwrap();
                }
                match (session.model.as_str(), session.polls) {
                    ("vanish", _) => continue,
                    // Parada desde a abertura: nunca trabalha nem responde.
                    ("stalled", _) => row.state = "idle".into(),
                    // O processo nem subiu: a lista mostra `working` na partida e depois o problema.
                    ("unborn", polls) if polls > 1 => {
                        row.state = "idle".into();
                        row.problema = Some("headless_nao_subiu".into());
                    }
                    ("hang", _) | (_, 1) => {}
                    ("ask", _) => row.state = "awaiting_input".into(),
                    ("page_dead", _) => {
                        row.state = "dead".into();
                        row.last_reply_at = Some(1.0);
                    }
                    ("limit" | "page_limit", _) => {
                        row.state = "idle".into();
                        row.limited = true;
                        row.limit_reset = Some("18h".into());
                    }
                    (model, polls) => {
                        if model == "solve" && polls == 2 {
                            std::fs::write(session.cwd.join("soma.txt"), "certo\n").unwrap();
                            std::fs::write(session.cwd.join("dobro.txt"), "certo\n").unwrap();
                        }
                        row.state = "idle".into();
                        row.last_reply_at = Some(1.0);
                    }
                }
                rows.push(row);
            }
            Ok(rows)
        }

        async fn history(&self, name: &str) -> Result<Vec<Value>, DriverError> {
            let (model, cwd) = self.sessions.lock().unwrap().get(name).map(|session| (session.model.clone(), session.cwd.clone())).unzip();
            assert_ne!(model.as_deref(), Some("panic"), "pânico de propósito no meio da execução");
            if matches!(model.as_deref(), Some("unborn" | "mute")) {
                return Ok(vec![json!({"kind": "user_msg", "text": "faça"})]);
            }
            if let (Some("cites"), Some(cwd)) = (model.as_deref(), &cwd) {
                return Ok(vec![json!({"kind": "assistant_msg", "text": format!("Veja {}/nota.txt", cwd.display())})]);
            }
            Ok(vec![json!({"kind": "user_msg", "text": "faça"}), json!({"kind": "assistant_msg", "text": "pronto"})])
        }

        async fn close(&self, name: &str) -> Closed {
            self.closed.lock().unwrap().push(name.to_owned());
            if self.kill_unconfirmed.load(Ordering::SeqCst)
                || self.unconfirmed_closes.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok()
            {
                return Closed::KillUnconfirmed;
            }
            let mut sessions = self.sessions.lock().unwrap();
            if sessions.get(name).is_some_and(|session| session.hidden > 0) {
                return Closed::Gone;
            }
            match sessions.remove(name) {
                Some(_) => Closed::Confirmed,
                None => Closed::Gone,
            }
        }

        async fn quotas(&self) -> Result<Value, DriverError> {
            self.quotas.lock().unwrap().pop_front().unwrap_or_else(|| Err(DriverError::Unknown("sem resposta".into())))
        }
    }

    pub(crate) fn competitor(id: &str, model: &str, effort: Option<&str>) -> Competitor {
        Competitor {
            id: id.into(),
            name: id.into(),
            harness: Harness::Claude,
            model: model.into(),
            effort: effort.map(str::to_owned),
            account: None,
            engine: None,
            engine_account: None,
            service_tier: hangar_session_open_policy::ServiceTier::Default,
        }
    }

    fn make_plan(toy: &Toy, competitors: Vec<Competitor>, parallel: usize, keep_copies: bool) -> Arc<Plan> {
        let suite = Suite::load(&toy.root.path().join("suite")).unwrap();
        Arc::new(Plan {
            paths: RunPaths { root: toy.root.path().join("bench"), run_id: "abc123-20261214-120000".into(), work_root: toy.root.path().join("work") },
            suite,
            cases: vec![toy.case.clone()],
            competitors,
            env: BenchEnv::Clean,
            repos: vec![("toy".into(), toy.clone.clone())],
            parallel,
            repeat: 1,
            keep_copies,
            versions: BTreeMap::from([("claude".to_owned(), Some("9.9.9 (Claude Code)".to_owned()))]),
            timing: FAST,
            pricing: Arc::new(Pricing::load(&toy.root.path().join("pricing"))),
            isolation: RunIsolation::default(),
            duel: None,
        })
    }

    fn record_of(plan: &Plan, exec: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(plan.paths.exec_dir(exec).join("record.json")).unwrap()).unwrap()
    }

    fn events_of(plan: &Plan, exec: &str) -> Vec<String> {
        std::fs::read_to_string(plan.paths.events_file())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|event| event["exec_id"] == exec)
            .map(|event| event["event"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn run_all(driver: &Arc<FakeDriver>, plan: &Arc<Plan>) -> Summary {
        run(driver.clone(), plan.clone(), &BTreeSet::new(), std::future::pending()).await.unwrap()
    }

    /// A cota de 7 dias no começo e no fim da rodada; a leitura que falha fica com o motivo e a rodada segue. A
    /// retomada regrava só a do fim.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_run_reads_the_7d_quota_at_start_and_end_and_a_failure_does_not_stop_it() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        std::fs::create_dir_all(plan.paths.run_dir()).unwrap();
        std::fs::write(plan.paths.run_file(), json!({"run_id": "abc123-20261214-120000", "env": "clean"}).to_string()).unwrap();
        let rows = |pct: f64| json!([{"id": "claude:/contas/a", "label": "a", "provedor": "claude", "estado": "lida", "ativa": false,
            "janelas": [{"rotulo": "7d", "pct": pct, "reset_ts": 900.0}]}]);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        *driver.quotas.lock().unwrap() = VecDeque::from([Ok(rows(40.0)), Err(DriverError::Unknown("caiu".into()))]);
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results[0].status, Some("ok"));
        let run_json = || serde_json::from_str::<Value>(&std::fs::read_to_string(plan.paths.run_file()).unwrap()).unwrap();
        let run_file = run_json();
        assert_eq!(run_file["quota"]["start"]["accounts"][0]["pct_7d"], 40.0, "{run_file}");
        assert!(run_file["quota"]["end"]["error"].as_str().is_some_and(|error| error.contains("caiu")), "{run_file}");
        assert_eq!(record_of(&plan, "TOY-1__cc")["account"], "claude:/contas/a", "a conta que a abertura disse");

        *driver.quotas.lock().unwrap() = VecDeque::from([Ok(rows(55.0))]);
        run(driver.clone(), plan.clone(), &BTreeSet::from(["TOY-1__cc".to_owned()]), std::future::pending()).await.unwrap();
        let run_file = run_json();
        assert_eq!((&run_file["quota"]["start"]["accounts"][0]["pct_7d"], &run_file["quota"]["end"]["accounts"][0]["pct_7d"]),
            (&json!(40.0), &json!(55.0)), "{run_file}");
    }

    /// Duas partidas seguidas que falham (a segunda é a nova tentativa sozinha) pausam o competidor: as execuções dele
    /// esperam sem registro nem pasta, e as do outro rodam todas.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_second_start_failure_pauses_the_competitor_and_the_others_go_on() {
        for (model, refused, reason) in [("nothing", 99, "a conta não abriu"), ("unborn", 0, "o programa do agente não abriu nesta máquina")] {
            let toy = toy::standard();
            let mut plan = Arc::into_inner(make_plan(&toy, vec![competitor("off", model, None), competitor("on", "solve", None)], 1, false)).unwrap();
            plan.repeat = 2;
            let plan = Arc::new(plan);
            let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
            driver.refuse(model, refused);
            let summary = run_all(&driver, &plan).await;
            let done: Vec<&str> = summary.results.iter().map(|result| result.exec_id.as_str()).collect();
            assert_eq!(done, ["TOY-1__on__r1", "TOY-1__on__r2"]);
            let paused: Vec<(&str, &str)> = summary.paused.iter().map(|paused| (paused.competitor.as_str(), paused.reason.as_str())).collect();
            assert_eq!(paused, [("off", reason)]);
            assert_eq!(driver.opens_of("off"), 2, "uma nova tentativa sozinha e nenhuma partida depois da pausa");
            assert!(!plan.paths.exec_dir("TOY-1__off__r1").exists() && !plan.paths.work_dir("TOY-1__off__r1").exists());
            assert_eq!(events_of(&plan, "TOY-1__off__r1").iter().filter(|event| *event == "start_failed").count(), 2);
            assert!(!events_of(&plan, "TOY-1__off__r1").contains(&"recorded".to_owned()));
            assert_eq!(driver.live(), 0);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_start_failure_is_retried_alone_and_leaves_no_pause() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        driver.refuse("solve", 1);
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results, [ExecResult { exec_id: "TOY-1__cc".into(), status: Some("ok"), pct: Some(100.0), error: None }]);
        assert_eq!((summary.paused.len(), driver.opens_of("cc")), (0, 2));
    }

    /// A partida que falhou com a sessão sem fechar espera o fechamento do fim da rodada, e aí a pasta dela também sai.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_failure_whose_session_closes_late_leaves_no_folder() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("off", "unborn", None)], 1, false);
        let driver = Arc::new(FakeDriver { unconfirmed_closes: AtomicUsize::new(1), ..FakeDriver::new(toy.root.path().join("transcripts")) });
        let summary = run_all(&driver, &plan).await;
        assert!(summary.left_open.is_empty(), "{:?}", summary.left_open);
        assert_eq!(driver.live(), 0);
        assert!(!plan.paths.exec_dir("TOY-1__off").exists() && !plan.paths.work_dir("TOY-1__off").exists());
    }

    /// Duas execuções em paralelo que falham juntas contam uma vez, e a falha de antes de um Tentar de novo não conta.
    #[test]
    fn parallel_failures_count_once_and_old_ones_do_not_count_after_a_restart() {
        let mut streak = Streak::default();
        let first = streak;
        assert!(!streak.failed(first) && !streak.failed(first));
        assert_eq!(streak.failures, 1);
        let second = streak;
        assert!(streak.failed(second), "a que chega ao limite pausa");
        assert_eq!(streak.failures, START_FAILURES);
        assert!(!streak.failed(second), "a que termina depois do Tentar de novo não pausa outra vez");
        streak.restart();
        assert!(!streak.failed(second));
        assert_eq!(streak.failures, 0);
    }

    /// Só a parada sem nenhuma resposta é partida que falhou; a queda no meio do trabalho segue como erro da execução.
    #[test]
    fn a_halt_is_a_start_failure_only_when_the_agent_never_answered() {
        let halt = |problem: Option<&str>, dead: bool, replied: bool| Halt { problem: problem.map(str::to_owned), dead, replied };
        let user = json!({"kind": "user_msg", "text": "faça"});
        let reply = json!({"kind": "assistant_msg", "text": "entre na conta"});
        let tool = json!({"kind": "tool_use", "tool_name": "Bash"});
        let quiet = Some(std::slice::from_ref(&user));
        assert!(start_failure(&halt(Some("headless_nao_subiu"), false, false), quiet).is_some());
        assert!(start_failure(&halt(Some("headless_nao_subiu"), false, false), None).is_some(), "sem a conversa vale o problema");
        assert_eq!(start_failure(&halt(Some("headless_nao_subiu"), false, false), Some(&[user.clone(), reply.clone()])), None);
        assert_eq!(start_failure(&halt(Some("headless_nao_subiu"), false, true), quiet), None);
        assert!(start_failure(&halt(Some("headless_sem_login"), false, true), Some(&[user.clone(), reply])).is_some(), "o aviso de login não é trabalho");
        assert_eq!(start_failure(&halt(Some("headless_sem_login"), false, true), Some(&[user.clone(), tool])), None);
        assert!(start_failure(&halt(None, true, false), quiet).is_some(), "fechou sem responder");
        assert_eq!(start_failure(&halt(None, true, false), None), None);
        assert_eq!(start_failure(&halt(Some("codex_sem_conexao"), false, false), quiet), None);
    }

    #[test]
    fn queue_interleaves_competitors_case_by_case() {
        let toy = toy::standard();
        let mut other = toy.case.clone();
        other.id = "TOY-2".into();
        let mut plan = Arc::into_inner(make_plan(&toy, vec![competitor("a", "solve", None), competitor("b", "solve", None)], 1, false)).unwrap();
        plan.cases.push(other);
        let ids: Vec<String> = plan_execs(&plan).into_iter().map(|exec| exec.id).collect();
        assert_eq!(ids, ["TOY-1__a", "TOY-1__b", "TOY-2__a", "TOY-2__b"]);
        assert_eq!(plan_execs(&plan)[0].session, "bench-abc123-TOY-1-a");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn solved_execution_leaves_a_complete_record_and_no_copy() {
        let toy = toy::standard();
        let mut plan = Arc::into_inner(make_plan(&toy, vec![competitor("cc", "solve", Some("high"))], 1, false)).unwrap();
        plan.cases[0].category = Some(crate::suite::Category::Back);
        let plan = Arc::new(plan);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results, [ExecResult { exec_id: "TOY-1__cc".into(), status: Some("ok"), pct: Some(100.0), error: None }]);
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!(record["status"], "ok");
        assert_eq!(record["category"], "back", "a categoria do caso vai no registro");
        assert_eq!(record["score"], json!({"new_ok": 2, "new_total": 2, "pct": 100.0, "regressions": 0, "missing_ids": 0}));
        assert_eq!(record["files_changed"], json!([{"path": "dobro.txt", "status": "A"}, {"path": "soma.txt", "status": "M"}]));
        assert_eq!(record["tokens"], json!({"input": 10, "cache_read": 100, "cache_write": 0, "output": 5}));
        assert_eq!((record["turns"].as_u64(), record["env"].as_str()), (Some(1), Some("clean")));
        assert_eq!(record["effective"]["effort"], "high");
        assert_eq!(record["effective"]["code_mode"], false);
        assert_eq!(record["effective"]["cli_version"], "9.9.9 (Claude Code)");
        assert_eq!((record["session"].as_str(), record["reply_file"].as_str()), (Some("bench-abc123-TOY-1-cc"), Some("reply.md")));
        assert!(record["base_sha"].as_str().is_some_and(|sha| sha.len() == 40), "{record}");
        assert!(record["time"]["agent_s"].is_u64() && record["time"]["setup_s"].is_u64() && record["time"]["grade_s"].is_u64(), "{record}");
        let exec_dir = plan.paths.exec_dir("TOY-1__cc");
        assert_eq!(std::fs::read_to_string(exec_dir.join("reply.md")).unwrap(), "pronto");
        assert!(std::fs::read_to_string(exec_dir.join("prompt.md")).unwrap().contains("Faça a soma e o dobro."));
        assert!(exec_dir.join("diff.patch").is_file() && exec_dir.join("junit.xml").is_file());
        assert_eq!(events_of(&plan, "TOY-1__cc"), ["copy_ready", "session_opened", "agent_done", "session_closed", "graded", "recorded"]);
        assert!(!plan.paths.work_dir("TOY-1__cc").exists(), "cópia apagada depois da nota");
        assert!(!plan.paths.run_work_dir().exists(), "a pasta das cópias da rodada sai vazia");
        assert_eq!(driver.closed(), ["bench-abc123-TOY-1-cc"]);
        let body = &driver.opened.lock().unwrap()[0];
        assert_eq!((body["bench_env"].as_str(), body["headless"].as_bool()), (Some("clean"), Some(true)));
        assert!(body["initial_prompt"].as_str().unwrap().contains("Faça a soma e o dobro."));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn parallel_limit_holds_and_each_competitor_gets_its_record() {
        let toy = toy::standard();
        let competitors = vec![competitor("a", "solve", None), competitor("b", "nothing", None), competitor("c", "nothing", None)];
        let plan = make_plan(&toy, competitors, 2, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results.len(), 3);
        assert!(driver.peak.load(Ordering::SeqCst) <= 2, "mais de 2 vivas");
        assert_eq!(record_of(&plan, "TOY-1__b")["score"]["pct"], 0.0);
        assert_eq!(record_of(&plan, "TOY-1__a")["score"]["pct"], 100.0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ask_limit_and_vanish_end_the_wait_with_their_status() {
        let toy = toy::standard();
        let competitors = vec![competitor("ask", "ask", None), competitor("lim", "limit", None), competitor("gone", "vanish", None)];
        let plan = make_plan(&toy, competitors, 3, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let asked = record_of(&plan, "TOY-1__ask");
        assert_eq!((asked["status"].as_str(), asked["score"]["new_total"].as_u64()), (Some("asked"), Some(2)), "asked dá nota");
        let limited = record_of(&plan, "TOY-1__lim");
        assert_eq!((limited["status"].as_str(), &limited["score"]), (Some("account_limit"), &Value::Null), "limite fica sem nota");
        assert_eq!(record_of(&plan, "TOY-1__gone")["status"], "agent_error");
        assert_eq!(driver.live(), 0, "todas fechadas");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_closes_and_grades_what_is_there() {
        let tests = format!("[tests]\nnew = [\"{NEW_SOMA}\", \"{NEW_DOBRO}\"]\npassing = [\"{OLD}\"]\n");
        let toy = toy::toy(&tests, "agent_timeout_s = 1\n", GRADE, 120);
        let plan = make_plan(&toy, vec![competitor("cc", "hang", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!((record["status"].as_str(), record["score"]["pct"].as_f64()), (Some("timeout"), Some(0.0)));
        assert_eq!(driver.closed(), ["bench-abc123-TOY-1-cc"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn session_that_never_started_by_the_deadline_is_agent_error_without_score() {
        let tests = format!("[tests]\nnew = [\"{NEW_SOMA}\", \"{NEW_DOBRO}\"]\npassing = [\"{OLD}\"]\n");
        let toy = toy::toy(&tests, "agent_timeout_s = 1\n", GRADE, 120);
        let plan = make_plan(&toy, vec![competitor("cc", "stalled", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        let summary = run_all(&driver, &plan).await;
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!((record["status"].as_str(), &record["score"]), (Some("agent_error"), &Value::Null), "sem nota, não 0%");
        let error = summary.results[0].error.as_deref();
        assert_eq!(error, Some("a sessão não começou a trabalhar antes do prazo"), "{:?}", summary.results);
        assert!(!events_of(&plan, "TOY-1__cc").contains(&"graded".to_owned()), "não passa pela nota");
        assert_eq!(driver.closed(), ["bench-abc123-TOY-1-cc"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn setup_broken_by_the_diff_scores_zero_and_setup_broken_at_start_is_setup_error() {
        let tests = format!("[tests]\nnew = [\"{NEW_SOMA}\", \"{NEW_DOBRO}\"]\npassing = [\"{OLD}\"]\n");
        // Passa na partida; com o dobro.txt que o agente cria, falha.
        let toy = toy::toy(&tests, "setup = [\"test ! -f dobro.txt\"]\n", GRADE, 120);
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!((record["status"].as_str(), record["grade_note"].as_str()), (Some("ok"), Some("setup_failed_after_agent_diff")));
        assert_eq!((record["score"]["pct"].as_f64(), record["score"]["regressions"].as_u64()), (Some(0.0), Some(1)));

        let broken = toy::toy(&tests, "setup = [\"exit 3\"]\n", GRADE, 120);
        let broken_plan = make_plan(&broken, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(broken.root.path().join("transcripts")));
        run_all(&driver, &broken_plan).await;
        assert_eq!(record_of(&broken_plan, "TOY-1__cc")["status"], "setup_error");
        assert!(driver.opened.lock().unwrap().is_empty(), "sem sessão quando o setup da partida falha");
        assert_eq!(events_of(&broken_plan, "TOY-1__cc"), ["copy_ready", "failed", "recorded"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn task_that_panics_is_an_execution_without_record_and_its_session_closes() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "panic", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results.len(), 1);
        let result = &summary.results[0];
        assert_eq!((result.exec_id.as_str(), result.status), ("TOY-1__cc", None));
        assert!(result.error.as_deref().is_some_and(|error| error.starts_with("a tarefa caiu")), "{result:?}");
        assert_eq!(driver.live(), 0, "a sessão da tarefa que caiu fecha no fim");
        assert!(events_of(&plan, "TOY-1__cc").contains(&"failed".to_owned()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn effort_that_did_not_run_invalidates() {
        let toy = toy::standard();
        // O transcript falso grava `high`.
        let plan = make_plan(&toy, vec![competitor("cc", "solve", Some("low"))], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!((record["status"].as_str(), record["invalid_reason"].as_str()), (Some("invalid"), Some("esforço não aplicado")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn kill_unconfirmed_keeps_the_agent_copy() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver { kill_unconfirmed: true.into(), ..FakeDriver::new(toy.root.path().join("transcripts")) });
        let summary = run_all(&driver, &plan).await;
        assert!(plan.paths.work_dir("TOY-1__cc").join("agent").is_dir(), "a cópia fica");
        assert!(!plan.paths.work_dir("TOY-1__cc").join("grade").exists());
        assert_eq!(record_of(&plan, "TOY-1__cc")["status"], "ok");
        // O fim da rodada tenta de novo e devolve o nome que não fechou.
        assert_eq!(summary.left_open, ["bench-abc123-TOY-1-cc"]);

        // A retomada fecha a sessão da execução já registrada e leva a cópia.
        driver.kill_unconfirmed.store(false, Ordering::SeqCst);
        let events = crate::record::read_events(&plan.paths.events_file()).unwrap();
        assert_eq!(events.unclosed.get("TOY-1__cc").map(String::as_str), Some("bench-abc123-TOY-1-cc"));
        let leftovers = close_leftovers(driver.as_ref(), &plan, &events).await;
        assert_eq!((leftovers.closed_late.as_slice(), leftovers.blocked.len()), (["bench-abc123-TOY-1-cc".to_owned()].as_slice(), 0));
        assert_eq!(driver.live(), 0);
        assert!(!plan.paths.work_dir("TOY-1__cc").exists(), "a cópia saiu depois de a sessão fechar");
        assert!(crate::record::read_events(&plan.paths.events_file()).unwrap().unclosed.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn repeat_runs_each_pair_n_times_with_suffixed_names_and_the_report_shows_the_variation() {
        let toy = toy::standard();
        let mut plan = Arc::into_inner(make_plan(&toy, vec![competitor("a", "solve", None), competitor("b", "nothing", None)], 1, false)).unwrap();
        plan.repeat = 2;
        let plan = Arc::new(plan);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        let summary = run_all(&driver, &plan).await;
        let ids: Vec<&str> = summary.results.iter().map(|result| result.exec_id.as_str()).collect();
        assert_eq!(ids, ["TOY-1__a__r1", "TOY-1__b__r1", "TOY-1__a__r2", "TOY-1__b__r2"]);
        assert_eq!(driver.closed(), ["bench-abc123-TOY-1-a-r1", "bench-abc123-TOY-1-b-r1", "bench-abc123-TOY-1-a-r2", "bench-abc123-TOY-1-b-r2"]);
        assert_eq!((record_of(&plan, "TOY-1__a__r1")["repeat"].as_u64(), record_of(&plan, "TOY-1__a__r2")["repeat"].as_u64()), (Some(1), Some(2)));

        // A retomada acha as quatro pelo nome com o sufixo.
        let events = crate::record::read_events(&plan.paths.events_file()).unwrap();
        assert_eq!(events.recorded.len(), 4);
        assert!(plan_execs(&plan).iter().all(|exec| events.recorded.contains(&exec.id)));

        let run = json!({"run_id": plan.paths.run_id, "env": "clean", "repeat": 2, "cases": ["TOY-1"],
            "competitors": plan.competitors.iter().map(crate::record::competitor_snapshot).collect::<Vec<_>>()});
        std::fs::write(plan.paths.run_file(), run.to_string()).unwrap();
        let (run, execs, unreadable) = crate::report::load(&plan.paths.run_dir()).unwrap();
        assert!(unreadable.is_empty(), "{unreadable:?}");
        let board = crate::report::build(&plan.paths.run_id, &run, &execs, unreadable, &plan.pricing);
        assert_eq!((board.competitors[0].mean_pct, board.competitors[0].executions), (Some(100.0), 2));
        assert_eq!(board.competitors[0].variation_by_case, BTreeMap::from([("TOY-1".to_owned(), 0.0)]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn claude_instructions_outside_the_copy_make_the_clean_env_partial() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "instructed", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!(record["env"], "clean_partial");
        // O CLAUDE.md da própria cópia é do repositório e não conta.
        assert_eq!(record["env_left_on"], json!(["claude_instructions:/home/u/.claude/CLAUDE.md"]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn close_confirmed_at_the_end_of_the_run_takes_the_agent_copy() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver { unconfirmed_closes: AtomicUsize::new(1), ..FakeDriver::new(toy.root.path().join("transcripts")) });
        let summary = run_all(&driver, &plan).await;
        assert_eq!(record_of(&plan, "TOY-1__cc")["status"], "ok");
        assert!(summary.left_open.is_empty(), "{:?}", summary.left_open);
        assert_eq!(driver.live(), 0);
        assert!(!plan.paths.work_dir("TOY-1__cc").exists(), "a sessão fechou no fim: a cópia do agente saiu");
        assert!(crate::record::read_events(&plan.paths.events_file()).unwrap().unclosed.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn open_without_answer_closes_the_session_that_shows_up_later() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver { open_times_out: true.into(), ..FakeDriver::new(toy.root.path().join("transcripts")) });
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results[0].status, Some("agent_error"));
        assert_eq!(driver.live(), 0, "a sessão que apareceu depois do prazo fechou");
        assert!(summary.left_open.is_empty());
        let closes = driver.closed();
        assert!(closes.len() >= 2 && closes.iter().all(|name| name == "bench-abc123-TOY-1-cc"), "{closes:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn interrupt_closes_live_sessions_and_resume_finishes_only_what_was_missing() {
        let toy = toy::standard();
        // Uma por vez: `b` só abre depois de `a` ter registro.
        let plan = make_plan(&toy, vec![competitor("a", "nothing", None), competitor("b", "hang", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        // "Ctrl+C" quando `b` abriu e segue trabalhando.
        let interrupt = {
            let driver = driver.clone();
            async move { driver.hang_opened.notified().await }
        };
        let summary = run(driver.clone(), plan.clone(), &BTreeSet::new(), interrupt).await.unwrap();
        assert!(summary.interrupted);
        assert_eq!(driver.live(), 0, "a viva fechou antes de sair");
        assert!(driver.closed().contains(&"bench-abc123-TOY-1-b".to_owned()));
        assert!(plan.paths.exec_dir("TOY-1__a").join("record.json").is_file());
        assert!(!plan.paths.exec_dir("TOY-1__b").join("record.json").exists());

        // Queda dura depois: a sessão de `b` ficou aberta no servidor.
        driver.open(json!({"name": "bench-abc123-TOY-1-b", "cwd": "/nada", "model": "hang"})).await.unwrap();
        *driver.override_model.lock().unwrap() = Some("solve".into());
        let events = crate::record::read_events(&plan.paths.events_file()).unwrap();
        assert_eq!(events.recorded, BTreeSet::from(["TOY-1__a".to_owned()]));
        let leftovers = close_leftovers(driver.as_ref(), &plan, &events).await;
        assert!(leftovers.blocked.is_empty() && leftovers.still_open.is_empty());
        assert_eq!(driver.live(), 0, "a retomada fechou a sobra pelo nome");
        let opened_before = driver.opened.lock().unwrap().len();
        let summary = run(driver.clone(), plan.clone(), &events.recorded, std::future::pending()).await.unwrap();
        assert_eq!(summary.results.iter().map(|r| r.exec_id.as_str()).collect::<Vec<_>>(), ["TOY-1__b"]);
        assert_eq!(driver.opened.lock().unwrap().len(), opened_before + 1, "só a que faltava abriu");
        assert_eq!(record_of(&plan, "TOY-1__b")["score"]["pct"], 100.0);
    }

    /// Lista roteirizada para a espera; acabou o roteiro, a sessão fica `idle`.
    struct Script(Mutex<VecDeque<Result<Vec<Row>, DriverError>>>);
    impl Driver for Script {
        async fn open(&self, _: Value) -> Result<Opened, DriverError> { unreachable!() }
        async fn list(&self) -> Result<Vec<Row>, DriverError> {
            self.0.lock().unwrap().pop_front().unwrap_or_else(|| Ok(vec![Row { name: "s".into(), state: "idle".into(), ..Row::default() }]))
        }
        async fn history(&self, _: &str) -> Result<Vec<Value>, DriverError> { unreachable!() }
        async fn close(&self, _: &str) -> Closed { unreachable!() }
        async fn quotas(&self) -> Result<Value, DriverError> { unreachable!() }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wait_treats_unknown_as_retry_and_needs_work_before_idle() {
        let row = |state: &str| Ok(vec![Row { name: "s".into(), state: state.into(), jsonl: Some("/t.jsonl".into()), ..Row::default() }]);
        // Idle sem ter trabalhado não termina; 503 no meio não derruba.
        let script = Script(Mutex::new(VecDeque::from([row("idle"), Err(DriverError::Unknown("503".into())), row("working"), row("idle")])));
        let mut jsonl = None;
        let end = wait(&script, "s", Duration::from_secs(5), &FAST, &mut jsonl).await;
        assert_eq!((end, jsonl.as_deref()), (AgentEnd::Done, Some("/t.jsonl")));

        let codex = Script(Mutex::new(VecDeque::from([Ok(vec![Row { name: "s".into(), state: "idle".into(),
            problema: Some("codex_limite_uso".into()), ..Row::default() }])])));
        assert_eq!(wait(&codex, "s", Duration::from_secs(5), &FAST, &mut None).await, AgentEnd::Limited(None), "a cota do Codex é limite, não erro");

        // Problema passageiro com a sessão parada não encerra; o mesmo que dura vira erro.
        let problem = |state: &str| Ok(vec![Row { name: "s".into(), state: state.into(), problema: Some("codex_sem_conexao".into()),
            ..Row::default() }]);
        let transient = Script(Mutex::new(VecDeque::from([problem("idle"), problem("idle"), row("working"), row("idle")])));
        assert_eq!(wait(&transient, "s", Duration::from_secs(5), &FAST, &mut None).await, AgentEnd::Done);
        let stuck = Script(Mutex::new(std::iter::repeat_n(problem("idle"), 100).collect()));
        let end = wait(&stuck, "s", Duration::from_secs(5), &FAST, &mut None).await;
        assert!(matches!(&end, AgentEnd::Error(detail) if detail.contains("codex_sem_conexao")), "{end:?}");

        let never = Script(Mutex::new(VecDeque::new()));
        let end = wait(&never, "s", Duration::from_millis(200), &FAST, &mut None).await;
        assert_eq!(end, AgentEnd::Error("a sessão não começou a trabalhar antes do prazo".to_owned()), "sem working nem resposta, idle não é fim");
    }

    /// Prazo estourado com a lista falhando desde a última leitura boa: não se viu o fim, e quem trabalhou também
    /// fica sem nota; a lista que voltou antes do prazo segue a regra de sempre.
    #[tokio::test(flavor = "multi_thread")]
    async fn wait_that_reaches_the_deadline_with_the_list_failing_is_an_error_with_the_last_error() {
        let row = |state: &str| Ok(vec![Row { name: "s".into(), state: state.into(), ..Row::default() }]);
        let down = || Err(DriverError::Unknown("servidor fora".into()));
        let worked = Script(Mutex::new(std::iter::once(row("working")).chain(std::iter::repeat_with(down).take(1000)).collect()));
        let end = wait(&worked, "s", Duration::from_millis(200), &FAST, &mut None).await;
        assert!(matches!(&end, AgentEnd::Error(detail) if detail.contains("servidor fora")), "{end:?}");

        let never = Script(Mutex::new(std::iter::repeat_with(down).take(1000).collect()));
        let end = wait(&never, "s", Duration::from_millis(200), &FAST, &mut None).await;
        assert!(matches!(&end, AgentEnd::Error(detail) if detail.contains("servidor fora") && !detail.contains("não começou")), "{end:?}");

        let back = Script(Mutex::new(
            [row("working"), down(), down()].into_iter().chain(std::iter::repeat_with(|| row("working")).take(1000)).collect(),
        ));
        assert_eq!(wait(&back, "s", Duration::from_millis(200), &FAST, &mut None).await, AgentEnd::Timeout, "a lista voltou antes do prazo");
    }

    /// Abertura sem resposta e lista fora do ar durante toda a espera: não dá para saber se a sessão nasceu, e a
    /// cópia fica para a retomada tentar de novo.
    #[tokio::test(flavor = "multi_thread")]
    async fn open_without_answer_and_the_list_down_keeps_the_copy_for_resume() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver { open_times_out: true.into(), list_fails: true.into(), ..FakeDriver::new(toy.root.path().join("transcripts")) });
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results[0].status, Some("agent_error"));
        assert_eq!(summary.left_open, ["bench-abc123-TOY-1-cc"]);
        assert!(plan.paths.work_dir("TOY-1__cc").join("agent").is_dir(), "a cópia fica");
        let events = crate::record::read_events(&plan.paths.events_file()).unwrap();
        assert_eq!(events.unclosed.get("TOY-1__cc").map(String::as_str), Some("bench-abc123-TOY-1-cc"));
    }

    /// Evento que não grava não para a rodada (o registro é a fonte), mas ela termina com erro.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn lost_events_end_the_run_with_an_error() {
        let toy = toy::standard();
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        std::fs::create_dir_all(plan.paths.run_dir()).unwrap();
        std::os::unix::fs::symlink("/dev/full", plan.paths.events_file()).unwrap();
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        let summary = run_all(&driver, &plan).await;
        assert_eq!(summary.results[0].status, Some("ok"), "o registro continua sendo a fonte");
        assert!(summary.events_lost >= 5, "{}", summary.events_lost);
        assert_eq!(summary.exit_code(), std::process::ExitCode::from(1));
    }

    /// O registro diz se a varredura rodou; sem transcript ou com a leitura falhando, o placar lista a execução e não
    /// a dá por limpa.
    #[tokio::test(flavor = "multi_thread")]
    async fn leak_scan_state_goes_to_the_record_and_the_report_lists_what_was_not_scanned() {
        let toy = toy::standard();
        let competitors = vec![competitor("ok", "solve", None), competitor("mute", "silent", None), competitor("bad", "unreadable", None)];
        let plan = make_plan(&toy, competitors, 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let state = |exec: &str| {
            let record = record_of(&plan, exec);
            (record["leak_scan"].as_str().map(str::to_owned), record["instructions_check"].as_str().map(str::to_owned))
        };
        assert_eq!(state("TOY-1__ok"), (Some("ok".to_owned()), Some("ok".to_owned())));
        let skipped = Some("skipped: sem transcript".to_owned());
        assert_eq!(state("TOY-1__mute"), (skipped.clone(), skipped));
        let (leak, instructions) = state("TOY-1__bad");
        assert!(leak.as_deref().is_some_and(|state| state.starts_with("failed: ")), "{leak:?}");
        assert!(instructions.as_deref().is_some_and(|state| state.starts_with("failed: ")), "{instructions:?}");

        let run = json!({"run_id": plan.paths.run_id, "env": "clean", "cases": ["TOY-1"],
            "competitors": plan.competitors.iter().map(crate::record::competitor_snapshot).collect::<Vec<_>>()});
        std::fs::write(plan.paths.run_file(), run.to_string()).unwrap();
        let (run, execs, unreadable) = crate::report::load(&plan.paths.run_dir()).unwrap();
        let text = crate::report::text(&crate::report::build(&plan.paths.run_id, &run, &execs, unreadable, &plan.pricing));
        assert!(text.contains("    sem varredura: 1 (TOY-1 vazamento skipped: sem transcript, instruções skipped: sem transcript)\n"), "{text}");
        assert!(text.contains("    sem varredura: 1 (TOY-1 vazamento failed: "), "{text}");
        assert!(!text.contains("suspeitas de vazamento\n  nenhuma\n"), "{text}");
        assert!(text.contains("  nenhuma nas execuções varridas; 2 sem varredura (listadas nos competidores)\n"), "{text}");
    }

    /// Com envelope, a abertura leva a cópia, as pastas da execução e o que some, e o registro grava o envelope que o
    /// servidor disse; sem envelope, `none` e nada no corpo.
    #[tokio::test(flavor = "multi_thread")]
    async fn isolation_goes_in_the_open_body_and_the_record_keeps_what_the_server_applied() {
        let toy = toy::standard();
        let plain = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plain).await;
        assert_eq!(record_of(&plain, "TOY-1__cc")["isolation"], "none");
        assert!(driver.opened.lock().unwrap()[0].get("bench_isolation").is_none());

        let toy = toy::standard();
        let hide = vec![toy.root.path().join("suite"), toy.clone.clone()];
        let plan = make_plan(&toy, vec![competitor("cc", "solve", None)], 1, false);
        let isolation = RunIsolation { name: "bwrap".to_owned(), reason: None, hide: Some(hide.clone()) };
        let plan = Arc::new(Plan { isolation, ..Arc::into_inner(plan).unwrap() });
        let driver = Arc::new(FakeDriver::new(toy.root.path().join("transcripts")));
        run_all(&driver, &plan).await;
        let work = plan.paths.work_dir("TOY-1__cc");
        let expected = json!({"copy": work.join("agent"), "scratch": work.join("scratch"),
            "history": plan.paths.exec_dir("TOY-1__cc").join("harness"), "hide": hide});
        assert_eq!(driver.opened.lock().unwrap()[0]["bench_isolation"], expected);
        let record = record_of(&plan, "TOY-1__cc");
        assert_eq!((record["isolation"].as_str(), record["status"].as_str(), record["suspect"].as_bool()), (Some("bwrap"), Some("ok"), Some(false)));
    }

    /// Conversa sem uso não gastou; com uma linha cortada, o uso pode estar nela e o que se leu é só parte do gasto.
    #[test]
    fn a_broken_transcript_of_a_failed_start_counts_as_unknown_spend() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("sessao.jsonl");
        let pricing = Pricing::load(dir.path());
        let user = json!({"type": "user", "timestamp": "2026-12-14T11:59:00.000Z", "message": {"role": "user", "content": "faça"}}).to_string();
        std::fs::write(&transcript, format!("{user}\n\n")).unwrap();
        let read = || start_usage(Harness::Claude, &transcript, false, &pricing).unwrap();
        assert_eq!(read(), StartSpend::default());
        let cut = "{\"type\":\"assistant\",\"message\":{\"usage\":";
        let priced = json!({"type": "assistant", "timestamp": "2026-12-14T12:00:00.000Z", "requestId": "req_1", "message": {"id": "msg_1", "model": "claude-opus-5-5",
            "role": "assistant", "content": [], "usage": {"input_tokens": 10, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "output_tokens": 100}}}).to_string();
        std::fs::write(&transcript, format!("{user}\n{cut}")).unwrap();
        assert_eq!(read(), StartSpend { spent: true, usd: None, partial: true });
        std::fs::write(&transcript, &priced).unwrap();
        let whole = read();
        assert!(whole.spent && !whole.partial && whole.usd.is_some_and(|usd| usd > 0.0), "{whole:?}");
        std::fs::write(&transcript, format!("{priced}\n{cut}")).unwrap();
        assert_eq!(read(), StartSpend { partial: true, ..whole });
    }
}
