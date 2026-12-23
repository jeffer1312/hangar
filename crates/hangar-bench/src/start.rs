//! Começo e retomada de uma rodada sem runtime próprio nem sinal do processo: a CLI e o servidor passam
//! pelo mesmo caminho, cada um com o driver e o cancelamento dele.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hangar_costs::pricing::Pricing;
use serde_json::{Value, json};

use crate::cli::{canonical, pick_competitors};
use crate::copy::has_commits;
use crate::driver::{self, BenchEnv, Closed, Driver};
use crate::duel::{self, asks::{self, Ask}};
use crate::error::ExecError;
use crate::estimate::{self, Estimate};
use crate::record::{self, EventLog, EventSummary, RunFile, RunLock, RunPaths, SuiteInfo};
use crate::runner::{self, Leftovers, Plan, RunIsolation, Timing};
use crate::suite::{Case, Category, Competitor, FORMAT, Suite};
use crate::view;

/// O pedido de uma rodada nova, já lido (flags da CLI ou corpo do `POST /api/bench/runs`).
#[derive(Debug, Clone)]
pub(crate) struct NewRun {
    pub suite: PathBuf,
    pub cases: Vec<String>,
    pub category: Option<Category>,
    pub competitors: Vec<String>,
    pub competitors_file: Option<PathBuf>,
    pub env: BenchEnv,
    /// O que faltar vem das rodadas anteriores da suíte.
    pub repos: Vec<(String, PathBuf)>,
    pub parallel: usize,
    pub repeat: u32,
    pub max_usd: Option<f64>,
    pub allow_unestimated: bool,
    pub keep_copies: bool,
    /// Um terço dos casos vira a prova final escondida.
    pub holdout: bool,
}

/// Suíte, casos, competidores e clones conferidos, antes de qualquer cópia.
#[derive(Debug, Clone)]
pub(crate) struct Selection {
    pub suite: Suite,
    pub cases: Vec<Case>,
    pub competitors: Vec<Competitor>,
    pub repos: Vec<(String, PathBuf)>,
    /// Os pedidos do duelo de layout; `None` na rodada de testes. Com eles, a pasta da suíte é a da própria rodada.
    pub duel: Option<Vec<Ask>>,
    /// Os arquivos do pedido livre, já abertos, com o nome que ganham na rodada.
    pub files: Vec<(String, Arc<File>)>,
}

/// Como a rodada roda: ritmo da espera, tabela de preços e se a máquina é conferida (versões dos CLIs e envelope
/// de leitura). Sem conferência, a rodada grava `isolation: "none"` e versões vazias.
#[derive(Clone)]
pub(crate) struct Setup {
    pub root: PathBuf,
    pub timing: Timing,
    pub pricing: Arc<Pricing>,
    pub probe: bool,
}

/// Os casos de `<suíte>/cases`, na ordem do nome; `wanted` vazio = todos.
pub(crate) fn load_cases(suite: &Suite, wanted: &[String]) -> Result<Vec<Case>, String> {
    let dir = suite.dir.join("cases");
    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|error| format!("{}: {error}", dir.display()))?
        .flatten()
        .filter(|entry| entry.path().join("case.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    if let Some(missing) = wanted.iter().find(|id| !ids.contains(id)) {
        return Err(format!("caso {missing:?} não está em {} (há: {})", dir.display(), ids.join(", ")));
    }
    let chosen: Vec<&String> = if wanted.is_empty() { ids.iter().collect() } else { wanted.iter().collect() };
    chosen.into_iter().map(|id| Case::load(&dir.join(id), suite).map_err(|error| error.to_string())).collect()
}

/// Os casos da categoria pedida; sem categoria pedida, todos.
pub(crate) fn by_category(cases: Vec<Case>, category: Option<Category>) -> Result<Vec<Case>, String> {
    let Some(category) = category else { return Ok(cases) };
    let chosen: Vec<Case> = cases.into_iter().filter(|case| case.category == Some(category)).collect();
    if chosen.is_empty() {
        return Err(format!("nenhum caso selecionado é da categoria {}", category.as_str()));
    }
    Ok(chosen)
}

fn repeated(ids: &[String]) -> Option<&String> {
    ids.iter().enumerate().find(|(at, id)| ids[..*at].contains(id)).map(|(_, id)| id)
}

/// Suíte, casos e competidores do `run` e do `estimate`. `env`: o ambiente do `run`; o competidor cujo harness
/// não o tem é recusado aqui, antes de qualquer cópia ou `setup`.
pub(crate) fn load_selection(
    root: &Path,
    suite_dir: Option<&Path>,
    wanted_cases: &[String],
    category: Option<Category>,
    wanted_competitors: &[String],
    competitors_file: Option<&Path>,
    env: Option<BenchEnv>,
) -> Result<(Suite, Vec<Case>, Vec<Competitor>), String> {
    let suite_dir = suite_dir.ok_or("falta --suite <dir>")?;
    // O mesmo id duas vezes vira a mesma execução, e a segunda apagaria a primeira; repetir é com `repeat`.
    for (field, wanted) in [("caso", wanted_cases), ("competidor", wanted_competitors)] {
        if let Some(twice) = repeated(wanted) {
            return Err(format!("{field} {twice:?} escolhido duas vezes; para repetir, use repeat"));
        }
    }
    let suite = Suite::load(&canonical(suite_dir)?).map_err(|error| error.to_string())?;
    let cases = by_category(load_cases(&suite, wanted_cases)?, category)?;
    let file = competitors_file.map_or_else(|| root.join("competitors.toml"), Path::to_owned);
    let competitors = pick_competitors(&file, wanted_competitors)?;
    if let Some(env) = env
        && let Some(refusal) = competitors.iter().find_map(|competitor| driver::env_unsupported(env, competitor))
    {
        return Err(refusal);
    }
    Ok((suite, cases, competitors))
}

fn commits_of<'a>(cases: &'a [Case], repo: &str) -> Vec<&'a str> {
    cases.iter().filter(|case| case.repo == repo).map(|case| case.commit.as_str()).collect()
}

/// As rodadas da suíte com o `run.json` de cada uma, a mais nova primeiro.
pub(crate) fn runs_of(root: &Path, suite: &Path) -> Vec<(String, Value)> {
    let Ok(wanted) = canonical(suite) else { return Vec::new() };
    view::run_ids(root)
        .into_iter()
        .filter_map(|run_id| {
            let run = view::read_run(root, &run_id).ok()?;
            let path = Path::new(run["suite"]["path"].as_str()?);
            let same = path == wanted || canonical(path).is_ok_and(|path| path == wanted);
            same.then_some((run_id, run))
        })
        .collect()
}

/// O clone de cada repositório nas rodadas da suíte: o da mais nova que ainda serve. Com `cases`, só os repositórios
/// deles, e a pasta precisa ter o commit de cada um; sem, basta o git ler a pasta.
pub(crate) fn remembered_repos(root: &Path, suite: &Path, cases: Option<&[Case]>) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    let mut refused = BTreeSet::new();
    for (_, run) in runs_of(root, suite) {
        for (name, clone) in run["repos"].as_object().into_iter().flatten() {
            let Some(clone) = clone.as_str().map(PathBuf::from) else { continue };
            let commits = cases.map(|cases| commits_of(cases, name));
            if found.contains_key(name) || commits.as_ref().is_some_and(Vec::is_empty) || refused.contains(&(name.clone(), clone.clone())) {
                continue;
            }
            match has_commits(&clone, &commits.unwrap_or_default()) {
                Ok(()) => {
                    found.insert(name.clone(), clone);
                }
                Err(reason) => {
                    eprintln!("hangar-server bench: a pasta lembrada do repositório {name:?} não serve: {} ({reason})", clone.display());
                    refused.insert((name.clone(), clone));
                }
            }
        }
    }
    found
}

/// Os clones da retomada: o gravado na rodada enquanto o git o lê, senão o de outra rodada da suíte que tenha os
/// commits. Sem outro, o gravado fica e a recusa diz qual sumiu.
fn resume_repos(root: &Path, suite: &Path, saved: &[(String, PathBuf)], extra: &[(String, PathBuf)], cases: &[Case]) -> Result<Vec<(String, PathBuf)>, String> {
    let mut given: BTreeMap<String, PathBuf> = saved.iter().cloned().collect();
    if given.values().any(|clone| has_commits(clone, &[]).is_err()) {
        let remembered = remembered_repos(root, suite, Some(cases));
        for (name, clone) in &mut given {
            if let Some(other) = remembered.get(name).filter(|_| has_commits(clone, &[]).is_err()) {
                eprintln!("hangar-server bench: a retomada usa outra pasta do repositório {name:?}: {} no lugar de {}", other.display(), clone.display());
                clone.clone_from(other);
            }
        }
    }
    given.extend(extra.iter().cloned());
    resolve_repos(&given.into_iter().collect::<Vec<_>>(), cases)
}

/// Clones de `--repo`, absolutos; todo repositório dos casos precisa de um.
pub(crate) fn resolve_repos(given: &[(String, PathBuf)], cases: &[Case]) -> Result<Vec<(String, PathBuf)>, String> {
    let resolve = |name: &str, clone: &Path| {
        let path = canonical(clone).map_err(|_| format!("a pasta do repositório {name:?} não existe: {}", clone.display()))?;
        has_commits(&path, &[]).map_err(|reason| format!("o git não leu a pasta do repositório {name:?}: {} ({reason})", clone.display()))?;
        Ok::<_, String>(path)
    };
    let repos: Vec<(String, PathBuf)> = given.iter().map(|(name, clone)| Ok((name.clone(), resolve(name, clone)?))).collect::<Result<_, String>>()?;
    for case in cases {
        if !repos.iter().any(|(name, _)| *name == case.repo) {
            return Err(ExecError::MissingRepo { repo: case.repo.clone() }.to_string());
        }
    }
    Ok(repos)
}

pub(crate) fn pairs(cases: &[Case], competitors: &[Competitor]) -> Vec<(String, Competitor)> {
    cases.iter().flat_map(|case| competitors.iter().map(|competitor| (case.id.clone(), competitor.clone()))).collect()
}

/// Por que o pedido não vira rodada; o clone que falta quem pede resolve dizendo a pasta.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Refusal {
    #[error("{0}")]
    Clone(String),
    #[error("{0}")]
    Other(String),
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

/// A seleção inteira do pedido, com os clones.
pub(crate) fn select(root: &Path, run: &NewRun) -> Result<Selection, Refusal> {
    let (suite, cases, competitors) =
        load_selection(root, Some(&run.suite), &run.cases, run.category, &run.competitors, run.competitors_file.as_deref(), Some(run.env))?;
    let mut repos = remembered_repos(root, &suite.dir, Some(&cases));
    repos.extend(run.repos.iter().cloned());
    let repos = resolve_repos(&repos.into_iter().collect::<Vec<_>>(), &cases).map_err(Refusal::Clone)?;
    for (name, clone) in &repos {
        has_commits(clone, &commits_of(&cases, name)).map_err(|reason| {
            Refusal::Clone(format!("a pasta do repositório {name:?} não tem o commit de alguma tarefa (falta um git fetch?): {} ({reason})", clone.display()))
        })?;
    }
    Ok(Selection { suite, cases, competitors, repos, duel: None, files: Vec::new() })
}

/// O custo previsto pela história da bancada.
pub(crate) fn estimate_of(root: &Path, selection: &Selection, repeat: u32, pricing: &Pricing) -> Estimate {
    estimate::estimate(&pairs(&selection.cases, &selection.competitors), &estimate::load_history(root, None), pricing, repeat)
}

/// A rodada reservada: id, trava e um `run.json` já em disco (sem versões nem envelope, que [`prepare`] confere).
pub(crate) struct Allocated {
    pub paths: RunPaths,
    pub lock: RunLock,
    pub run_file: RunFile,
}

/// Reserva a rodada sem esperar nada de fora: quem pede recebe o id na hora, e a queda logo depois já deixa um
/// `run.json` que a retomada lê. A suíte do duelo passa a ser a pasta da rodada, que só agora tem id.
pub(crate) fn allocate(root: &Path, work_root: &Path, run: &NewRun, selection: &mut Selection, estimate: &Estimate) -> Result<Allocated, String> {
    let mut run_id = record::new_run_id();
    while root.join("runs").join(&run_id).exists() {
        run_id = record::new_run_id();
    }
    let paths = RunPaths { root: root.to_owned(), run_id: run_id.clone(), work_root: work_root.to_owned() };
    let lock = RunLock::acquire(&paths.run_dir())?;
    if selection.duel.is_some() {
        selection.suite.dir = paths.run_dir();
    }
    if let Err(error) = keep_files(&paths.files_dir(), &selection.files) {
        drop(lock);
        if let Err(removed) = std::fs::remove_dir_all(paths.run_dir()) {
            eprintln!("hangar-server bench: {}: {removed}", paths.run_dir().display());
        }
        return Err(error);
    }
    let run_file = RunFile {
        format: FORMAT,
        run_id,
        created_ts: record::now_ts(),
        suite: SuiteInfo { path: selection.suite.dir.to_string_lossy().into_owned(), commit: None, dirty: false },
        cases: selection.cases.iter().map(|case| case.id.clone()).collect(),
        competitors: selection.competitors.iter().map(record::competitor_snapshot).collect(),
        env: run.env.name(),
        category: run.category,
        repos: selection.repos.iter().map(|(name, clone)| (name.clone(), clone.to_string_lossy().into_owned())).collect(),
        parallel: run.parallel,
        repeat: run.repeat,
        keep_copies: run.keep_copies,
        work_root: work_root.to_string_lossy().into_owned(),
        versions: BTreeMap::new(),
        estimate: estimate::to_json(estimate, run.max_usd, run.allow_unestimated),
        isolation: "none".to_owned(),
        isolation_reason: None,
        holdout: run.holdout.then(|| crate::holdout::to_json(crate::holdout::new_seed(), &selection.cases.iter().map(|case| case.id.clone()).collect::<Vec<_>>())),
        kind: selection.duel.is_some().then_some(duel::KIND),
        duel: selection.duel.as_ref().map(|asks| json!({"asks": asks})),
        prepared: false,
    };
    run_file.write(&paths.run_file()).map_err(|error| format!("{}: {error}", paths.run_file().display()))?;
    Ok(Allocated { paths, lock, run_file })
}

/// A rodada guarda os arquivos dela: o original do envio some com o tempo, e a retomada ainda precisa deles.
fn keep_files(dir: &Path, files: &[(String, Arc<File>)]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for (name, file) in files {
        let path = dir.join(name);
        File::create(&path).and_then(|mut kept| std::io::copy(&mut &**file, &mut kept)).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(())
}

/// O envelope quando a máquina não é conferida.
fn unprobed() -> RunIsolation {
    RunIsolation { name: "none".to_owned(), reason: Some("a máquina não foi conferida nesta rodada".to_owned()), hide: None }
}

/// Confere a suíte e a máquina, completa o `run.json` e monta o plano.
pub(crate) async fn prepare(setup: &Setup, allocated: Allocated, selection: Selection, run: &NewRun) -> Result<(Arc<Plan>, RunLock), String> {
    let Allocated { paths, lock, mut run_file } = allocated;
    let (commit, dirty) = if selection.duel.is_some() {
        (None, false)
    } else {
        let (commit, dirty) = runner::suite_commit(&selection.suite.dir).await;
        match (&commit, dirty) {
            (None, _) => eprintln!("hangar-server bench: aviso: a suíte não está num repositório git; o run.json fica sem o commit dela"),
            (Some(_), true) => eprintln!("hangar-server bench: aviso: a suíte tem mudança fora do commit; o run.json marca dirty"),
            (Some(_), false) => {}
        }
        (commit, dirty)
    };
    let (versions, isolation) = if setup.probe {
        (runner::cli_versions(&runner::harnesses(&selection.competitors)).await, runner::isolation(&paths, &selection.suite.dir, &selection.repos).await)
    } else {
        (BTreeMap::new(), unprobed())
    };
    run_file.suite.commit = commit;
    run_file.suite.dirty = dirty;
    run_file.versions.clone_from(&versions);
    run_file.isolation.clone_from(&isolation.name);
    run_file.isolation_reason.clone_from(&isolation.reason);
    run_file.prepared = true;
    run_file.write(&paths.run_file()).map_err(|error| format!("{}: {error}", paths.run_file().display()))?;
    let plan = Arc::new(Plan {
        paths,
        suite: selection.suite,
        cases: selection.cases,
        competitors: selection.competitors,
        env: run.env,
        repos: selection.repos,
        parallel: run.parallel,
        repeat: run.repeat,
        keep_copies: run.keep_copies,
        versions,
        timing: setup.timing,
        pricing: setup.pricing.clone(),
        isolation,
        duel: selection.duel,
    });
    Ok((plan, lock))
}

/// A retomada pronta para rodar: as sobras fechadas e o que pular.
pub(crate) struct Resumed {
    pub plan: Arc<Plan>,
    pub lock: RunLock,
    pub events: EventSummary,
    pub leftovers: Leftovers,
    /// Execuções com registro, as presas (sessão que não fechou) e as de quem saiu da comparação.
    pub skip: BTreeSet<String>,
}

/// O caminho do `--resume`: relê o `run.json`, trava a rodada, fecha as sessões que sobraram da tentativa anterior e
/// diz o que já tem registro. `extra_repos` vence o gravado (clone que mudou de lugar).
pub(crate) async fn resume<D: Driver>(
    driver: &D,
    setup: &Setup,
    run_id: &str,
    extra_repos: &[(String, PathBuf)],
    parallel: Option<usize>,
) -> Result<Resumed, String> {
    let root = setup.root.clone();
    let saved = record::read_run(&root.join("runs").join(run_id).join("run.json"))?;
    // A rodada continua na raiz em que começou; a gravada antes do campo ganha a de agora.
    let work_root = saved.work_root.clone().map_or_else(|| record::work_root(&root), Ok).map_err(|message| format!("raiz das cópias: {message}"))?;
    let paths = RunPaths { root, run_id: run_id.to_owned(), work_root };
    let (suite, cases, repos) = if let Some(asks) = &saved.duel {
        let cases: Vec<Case> = asks.iter().map(asks::case_of).collect();
        // Só o pedido livre num projeto tem repositório.
        let repos = if saved.repos.is_empty() {
            Vec::new()
        } else {
            let (saved, wanted) = (saved.repos.clone(), cases.clone());
            tokio::task::spawn_blocking(move || resolve_repos(&saved, &wanted)).await.map_err(|error| error.to_string())??
        };
        (duel::suite_in(paths.run_dir()), cases, repos)
    } else {
        let suite = Suite::load(&saved.suite_path).map_err(|error| error.to_string())?;
        let cases = load_cases(&suite, &saved.cases)?;
        let (root, dir, saved, extra, wanted) = (paths.root.clone(), suite.dir.clone(), saved.repos.clone(), extra_repos.to_vec(), cases.clone());
        let repos = tokio::task::spawn_blocking(move || resume_repos(&root, &dir, &saved, &extra, &wanted)).await.map_err(|error| error.to_string())??;
        (suite, cases, repos)
    };
    let env = driver::parse_env(&saved.env).ok_or_else(|| format!("run.json: env {:?} desconhecido", saved.env))?;
    // Antes de ler os eventos e de fechar qualquer sessão: outro processo na mesma rodada é recusado.
    let lock = RunLock::acquire(&paths.run_dir())?;
    let events = record::read_events(&paths.events_file()).map_err(|error| format!("{}: {error}", paths.events_file().display()))?;
    let (commit, dirty) = if saved.duel.is_some() { (None, false) } else { runner::suite_commit(&suite.dir).await };
    if saved.prepared && commit != saved.suite_commit {
        eprintln!("hangar-server bench: aviso: a suíte mudou de commit desde o começo da rodada ({:?} → {commit:?})", saved.suite_commit);
    }
    let isolation = if setup.probe { runner::isolation(&paths, &suite.dir, &repos).await } else { unprobed() };
    let versions = if saved.prepared {
        saved.versions
    } else {
        // A queda pegou a rodada antes do `prepare`: sem completar, cada registro sairia sem as versões dos CLIs e a
        // rodada ficaria marcada sem envelope.
        let versions = if setup.probe { runner::cli_versions(&runner::harnesses(&saved.competitors)).await } else { BTreeMap::new() };
        complete_run_file(&paths.run_file(), commit, dirty, &versions, &isolation)?;
        versions
    };
    let plan = Arc::new(Plan {
        paths,
        suite,
        cases,
        competitors: saved.competitors,
        env,
        repos,
        parallel: parallel.unwrap_or(saved.parallel),
        repeat: saved.repeat,
        keep_copies: saved.keep_copies,
        versions,
        timing: setup.timing,
        pricing: setup.pricing.clone(),
        isolation,
        duel: saved.duel,
    });
    let leftovers = runner::close_leftovers(driver, &plan, &events).await;
    let mut skip = events.recorded.clone();
    skip.extend(leftovers.blocked.iter().cloned());
    // Ilegível é erro: sem saber quem saiu, a retomada gastaria com ele de novo.
    let dropped = crate::service::state_in(&plan.paths.run_dir())?.map(|state| state.dropped).unwrap_or_default();
    skip.extend(runner::plan_execs(&plan).into_iter().filter(|exec| dropped.contains(&plan.competitors[exec.competitor].id)).map(|exec| exec.id));
    Ok(Resumed { plan, lock, events, leftovers, skip })
}

/// O que o `prepare` gravaria, no `run.json` de uma rodada que caiu antes dele.
fn complete_run_file(path: &Path, commit: Option<String>, dirty: bool, versions: &BTreeMap<String, Option<String>>, isolation: &RunIsolation) -> Result<(), String> {
    let mut run = record::read_run_value(path)?;
    run["suite"]["commit"] = json!(commit);
    run["suite"]["dirty"] = json!(dirty);
    run["versions"] = json!(versions);
    run["isolation"] = json!(isolation.name);
    run["isolation_reason"] = json!(isolation.reason);
    run["prepared"] = json!(true);
    let bytes = serde_json::to_vec_pretty(&run).map_err(|error| error.to_string())?;
    hangar_core::fs::atomic_write(path, &bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// Fecha pelo nome, sem suíte nem clone, as sessões que sobraram da tentativa anterior: a retomada que falhou e a
/// queda repetida deixariam o agente trabalhando e gastando até alguém tocar em Continuar. Volta as que não fecharam.
///
/// # Errors
///
/// Trava de outro processo vivo (as sessões são da rodada dele) ou `events.jsonl` que não abre.
pub(crate) async fn close_orphans<D: Driver>(driver: &D, root: &Path, run_id: &str) -> Result<Vec<String>, String> {
    let dir = root.join("runs").join(run_id);
    let _lock = RunLock::acquire(&dir)?;
    let events_file = dir.join("events.jsonl");
    let at = |error: std::io::Error| format!("{}: {error}", events_file.display());
    let summary = record::read_events(&events_file).map_err(at)?;
    let mut names: BTreeMap<String, String> = summary.unclosed.iter().map(|(exec, name)| (name.clone(), exec.clone())).collect();
    names.extend(summary.sessions.iter().filter(|(exec, _)| !summary.recorded.contains(*exec)).map(|(exec, name)| (name.clone(), exec.clone())));
    // A queda entre abrir a sessão e gravar `session_opened` deixa só o nome planejado.
    let planned = record::read_run_value(&dir.join("run.json")).map(|run| crate::view::planned(&run)).unwrap_or_default();
    for exec in planned.into_iter().filter(|exec| !summary.recorded.contains(&exec.id)) {
        names.entry(exec.session).or_insert(exec.id);
    }
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let listed: Option<BTreeSet<String>> = driver.list().await.ok().map(|rows| rows.into_iter().map(|row| row.name).collect());
    let events = EventLog::open(&events_file).map_err(at)?;
    let mut open = Vec::new();
    for (name, exec) in names {
        let closed = if listed.as_ref().is_some_and(|listed| !listed.contains(&name)) { Closed::Gone } else { driver.close(&name).await };
        // Sem evento na execução registrada: a retomada ainda a vê sem fechar e apaga a cópia que ela guardou.
        if !summary.recorded.contains(&exec) {
            events.emit("session_closed", &exec, json!({"session": name, "result": runner::closed_label(&closed), "phase": "resume"}));
        }
        if matches!(closed, Closed::KillUnconfirmed | Closed::Failed(_)) {
            open.push(name);
        }
    }
    Ok(open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_id_twice_is_refused_before_loading_anything() {
        let ids = |list: &[&str]| list.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        assert_eq!(repeated(&ids(&["A", "B", "A"])).map(String::as_str), Some("A"));
        assert_eq!(repeated(&ids(&["A", "B"])), None);
        let dir = tempfile::tempdir().unwrap();
        let refused = load_selection(dir.path(), Some(dir.path()), &ids(&["A", "A"]), None, &ids(&["c"]), None, None).unwrap_err();
        assert!(refused.contains("duas vezes"), "{refused}");
        let refused = load_selection(dir.path(), Some(dir.path()), &[], None, &ids(&["c", "c"]), None, None).unwrap_err();
        assert!(refused.contains("competidor"), "{refused}");
    }

    /// A pasta da rodada mais nova sumiu: vale a de uma anterior que ainda tem o commit das tarefas, também na retomada.
    #[cfg(unix)]
    #[test]
    fn the_remembered_clone_is_the_newest_one_that_still_serves() {
        let toy = crate::grade::tests::toy::standard();
        let path = canonical(toy.root.path()).unwrap();
        let (root, suite, gone) = (path.join("bench"), path.join("suite"), path.join("gone"));
        let run = |id: &str, created: f64, suite: &Path, clone: &Path| {
            let run_dir = root.join("runs").join(id);
            std::fs::create_dir_all(&run_dir).unwrap();
            std::fs::write(run_dir.join("run.json"), json!({"run_id": id, "created_ts": created, "suite": {"path": suite}, "repos": {"toy": clone}}).to_string()).unwrap();
        };
        run("old", 1.0, &suite, &toy.clone);
        run("new", 2.0, &suite, &gone);
        run("other", 3.0, &path.join("another"), &path);
        let cases = [toy.case.clone()];
        let kept = vec![("toy".to_owned(), canonical(&toy.clone).unwrap())];
        assert_eq!(remembered_repos(&root, &suite, Some(&cases)), BTreeMap::from([("toy".to_owned(), toy.clone.clone())]));
        assert_eq!(resume_repos(&root, &suite, &[("toy".to_owned(), gone.clone())], &[], &cases), Ok(kept));
        let elsewhere = [Case { commit: "0".repeat(40), ..toy.case.clone() }];
        assert!(remembered_repos(&root, &suite, Some(&elsewhere)).is_empty(), "clone sem o commit da tarefa não serve");
        let refused = resume_repos(&root, &suite, &[("toy".to_owned(), gone)], &[], &elsewhere).unwrap_err();
        assert!(refused.contains("\"toy\""), "{refused}");
    }

    /// A queda entre abrir a sessão e gravar `session_opened`: só o `run.json` sabe o nome, e a sessão fecha.
    #[cfg(unix)]
    #[tokio::test]
    async fn orphans_without_session_opened_close_by_the_planned_name() {
        let dir = tempfile::tempdir().unwrap();
        let run_dir = dir.path().join("runs").join("r1abcdef");
        std::fs::create_dir_all(&run_dir).unwrap();
        let run = json!({"run_id": "r1abcdef", "cases": ["A", "B"], "competitors": [{"id": "c"}], "repeat": 1});
        std::fs::write(run_dir.join("run.json"), run.to_string()).unwrap();
        std::fs::write(run_dir.join("events.jsonl"), format!("{}\n", json!({"event": "recorded", "exec_id": "B__c", "ts": 1.0}))).unwrap();
        let driver = crate::runner::tests::FakeDriver::new(dir.path().join("transcripts"));
        let name = record::session_name("r1abcdef", "A", "c", None);
        driver.open(json!({"name": name, "model": "stalled", "cwd": dir.path()})).await.unwrap();
        assert_eq!(close_orphans(&driver, dir.path(), "r1abcdef").await, Ok(Vec::new()));
        assert_eq!(driver.closed(), [name], "a execução registrada não é sobra");
        assert_eq!(driver.live(), 0);
    }
}
