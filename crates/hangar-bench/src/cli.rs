//! Argumentos do `hangar-server bench`, lidos à mão como nos outros subcomandos.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use hangar_costs::pricing::{Pricing, default_dir};
use serde::Serialize;

use crate::driver::{self, BenchEnv, HttpDriver};
use crate::error::ExecError;
use crate::estimate;
use crate::grade::{self, Grading, Lists};
use crate::junit::Results;
use crate::record::{self, RunFile, RunPaths, SuiteInfo};
use crate::report;
use crate::runner::{self, Plan, Summary, Timing};
use crate::suite::{Case, Category, Competitor, FORMAT, Suite, load_case, load_case_unvalidated};

const USAGE: &str = "hangar-server bench gen …  (gerador de casos: hangar-server bench gen --help)\n\
hangar-server bench case check <caso> [--validate [--write] --repo <nome>=<clone>]\n\
hangar-server bench grade <caso> --diff <patch> --repo <nome>=<clone> [--json]\n\
hangar-server bench run --suite <dir> --competitors a,b --repo <nome>=<clone> [--cases x,y] [--category back|front]\n\
    [--env clean|user|user_no_memory] [--parallel N] [--repeat N] [--max-usd N] [--allow-unestimated] [--keep-copies] [--competitors-file <arquivo>]\n\
hangar-server bench run --resume <run_id> [--repo <nome>=<clone>] [--parallel N]\n\
hangar-server bench estimate --suite <dir> --competitors a,b [--cases x,y] [--category back|front] [--repeat N] [--competitors-file <arquivo>]\n\
hangar-server bench report <run_id> [--json]\n\
  case check: confere o formato do caso (a pasta cases/<id> de uma suíte) e imprime o resumo\n\
    --validate  roda a nota na partida e com o solution.patch e confere as listas de [tests]\n\
    --write     grava as listas descobertas no case.toml\n\
  grade: nota de um diff qualquer (o JUnit decide; o código de saída do comando não)\n\
  run: abre uma sessão por caso × competidor no servidor desta máquina, dá a nota e grava em ~/.hangar/bench/runs\n\
    --env        clean (padrão: sem plugins, skills, hooks e memórias do usuário), user ou user_no_memory\n\
                 (o do usuário sem a memória de conversas antigas)\n\
    --category   só os casos com essa category no case.toml (com --cases, a interseção)\n\
    --parallel   sessões vivas ao mesmo tempo (padrão 1)\n\
    --repeat     execuções de cada caso × competidor na mesma rodada, para medir a variação (padrão 1)\n\
    --max-usd    não começa se a estimativa passar disso (ou se houver execução sem base, salvo --allow-unestimated)\n\
    --resume     termina só as execuções sem registro de uma rodada interrompida\n\
  estimate: o custo previsto pelas rodadas anteriores, sem rodar\n\
  report: placar da rodada (média, regressões, custo, tempo, sem nota, testes que todos erram, vazamento)\n\
  --competitors-file: padrão ~/.hangar/bench/competitors.toml\n\
  --repo: clone local do repositório do caso, só lido";

/// `server`: endereço e senha do servidor desta máquina, resolvidos só pelo `run`; conferir um caso, dar
/// nota e estimar não precisam do servidor no ar.
pub fn cli(args: &[String], server: impl FnOnce() -> Result<(String, String), String>) -> ExitCode {
    if args.first().map(String::as_str) == Some("gen") {
        return crate::generate::cli(&args[1..], server);
    }
    if args.iter().any(|arg| matches!(arg.as_str(), "--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let parsed = match Args::parse(args) {
        Ok(parsed) => parsed,
        Err(message) => return usage_error(&message),
    };
    let words: Vec<&str> = parsed.positional.iter().map(String::as_str).collect();
    if !matches!(words.as_slice(), ["run"] | ["estimate"]) && parsed.run_flag_used() {
        return usage_error("--suite, --competitors, --cases, --category, --env, --parallel, --max-usd, --resume e afins são do run e do estimate");
    }
    match words.as_slice() {
        ["run"] => match &parsed.resume {
            Some(run_id) => {
                if parsed.suite.is_some() || !parsed.competitors.is_empty() || !parsed.cases.is_empty() || parsed.category.is_some() || parsed.env.is_some()
                    || parsed.repeat.is_some() || parsed.max_usd.is_some() || parsed.allow_unestimated || parsed.keep_copies || parsed.competitors_file.is_some()
                {
                    return usage_error("--resume só aceita --repo e --parallel: o resto (casos, categoria, competidores, ambiente) vem do run.json");
                }
                resume(run_id, &parsed, server)
            }
            None => run_new(&parsed, server),
        },
        ["estimate"] => {
            if parsed.resume.is_some() || parsed.env.is_some() || parsed.parallel.is_some() || parsed.keep_copies || parsed.max_usd.is_some() || parsed.allow_unestimated {
                return usage_error("estimate aceita --suite, --competitors, --cases, --category, --repeat e --competitors-file");
            }
            estimate_only(&parsed)
        }
        ["case", "check", dir] if !parsed.validate => {
            if parsed.write || !parsed.repos.is_empty() || parsed.diff.is_some() || parsed.json {
                return usage_error("--write e --repo só valem com --validate");
            }
            case_check(Path::new(dir))
        }
        ["case", "check", dir] => {
            if parsed.diff.is_some() || parsed.json {
                return usage_error("--diff e --json não valem no case check");
            }
            case_validate(Path::new(dir), &parsed.repos, parsed.write, &[])
        }
        ["grade", dir] => {
            if parsed.validate || parsed.write {
                return usage_error("--validate e --write são do case check");
            }
            let Some(diff) = &parsed.diff else { return usage_error("grade precisa de --diff <patch>") };
            grade_diff(Path::new(dir), diff, &parsed.repos, parsed.json)
        }
        ["report", run_id] => {
            if parsed.validate || parsed.write || parsed.diff.is_some() || !parsed.repos.is_empty() {
                return usage_error("report aceita só --json");
            }
            show_report(run_id, parsed.json)
        }
        _ => usage_error("comando inválido"),
    }
}

#[derive(Debug, Default)]
struct Args {
    positional: Vec<String>,
    repos: Vec<(String, PathBuf)>,
    diff: Option<PathBuf>,
    json: bool,
    validate: bool,
    write: bool,
    suite: Option<PathBuf>,
    competitors: Vec<String>,
    competitors_file: Option<PathBuf>,
    cases: Vec<String>,
    category: Option<Category>,
    env: Option<BenchEnv>,
    parallel: Option<usize>,
    repeat: Option<u32>,
    max_usd: Option<f64>,
    allow_unestimated: bool,
    keep_copies: bool,
    resume: Option<String>,
}

impl Args {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            let mut value = |flag: &str| rest.next().cloned().ok_or_else(|| format!("{flag} precisa de um valor"));
            match arg.as_str() {
                "--repo" => {
                    let (name, clone) = parse_repo(&value("--repo")?)?;
                    if parsed.repos.iter().any(|(seen, _)| *seen == name) {
                        return Err(format!("--repo {name} repetido"));
                    }
                    parsed.repos.push((name, clone));
                }
                "--diff" => parsed.diff = Some(PathBuf::from(value("--diff")?)),
                "--suite" => parsed.suite = Some(PathBuf::from(value("--suite")?)),
                "--competitors" => parsed.competitors = list(&value("--competitors")?),
                "--competitors-file" => parsed.competitors_file = Some(PathBuf::from(value("--competitors-file")?)),
                "--cases" => parsed.cases = list(&value("--cases")?),
                "--category" => {
                    let text = value("--category")?;
                    parsed.category = Some(Category::parse(&text).ok_or_else(|| format!("--category {text:?}: use back ou front"))?);
                }
                "--env" => {
                    let text = value("--env")?;
                    parsed.env = Some(driver::parse_env(&text).ok_or_else(|| format!("--env {text:?}: use clean, user ou user_no_memory"))?);
                }
                "--parallel" => {
                    let text = value("--parallel")?;
                    parsed.parallel = Some(text.parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("--parallel {text:?}: use um inteiro maior que 0"))?);
                }
                "--repeat" => {
                    let text = value("--repeat")?;
                    parsed.repeat = Some(text.parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("--repeat {text:?}: use um inteiro maior que 0"))?);
                }
                "--max-usd" => {
                    let text = value("--max-usd")?;
                    parsed.max_usd = Some(text.parse().ok().filter(|n: &f64| n.is_finite() && *n >= 0.0).ok_or_else(|| format!("--max-usd {text:?}: use um valor em dólares"))?);
                }
                "--allow-unestimated" => parsed.allow_unestimated = true,
                "--keep-copies" => parsed.keep_copies = true,
                "--resume" => parsed.resume = Some(value("--resume")?),
                "--json" => parsed.json = true,
                "--validate" => parsed.validate = true,
                "--write" => parsed.write = true,
                flag if flag.starts_with("--") => return Err(format!("opção desconhecida {flag}")),
                word => parsed.positional.push(word.to_owned()),
            }
        }
        if parsed.write && !parsed.validate {
            return Err("--write só vale com --validate".to_owned());
        }
        Ok(parsed)
    }

    fn run_flag_used(&self) -> bool {
        self.suite.is_some() || !self.competitors.is_empty() || self.competitors_file.is_some() || !self.cases.is_empty()
            || self.category.is_some() || self.env.is_some() || self.parallel.is_some() || self.repeat.is_some() || self.max_usd.is_some() || self.allow_unestimated
            || self.keep_copies || self.resume.is_some()
    }
}

/// `<nome>=<clone>` do `--repo`.
pub(crate) fn parse_repo(text: &str) -> Result<(String, PathBuf), String> {
    text.split_once('=')
        .filter(|(name, clone)| !name.is_empty() && !clone.is_empty())
        .map(|(name, clone)| (name.to_owned(), PathBuf::from(clone)))
        .ok_or_else(|| format!("--repo {text:?}: use <nome>=<clone>"))
}

/// `a,b` → `["a", "b"]`, sem itens vazios.
pub(crate) fn list(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect()
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("hangar-server bench: {message}\n{USAGE}");
    ExitCode::from(2)
}

fn case_check(dir: &Path) -> ExitCode {
    match load_case(dir) {
        Ok((suite, case)) => {
            print!("{}", summary(&suite, &case));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("hangar-server bench: {error}");
            ExitCode::from(2)
        }
    }
}

#[derive(Serialize)]
struct GradeOutput<'a> {
    status: &'a str,
    #[serde(flatten)]
    grading: &'a Grading,
}

#[derive(Serialize)]
struct GradeFailure<'a> {
    status: &'a str,
    error: String,
}

fn grade_diff(dir: &Path, diff_file: &Path, repos: &[(String, PathBuf)], json: bool) -> ExitCode {
    let (_suite, case) = match load_case(dir) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("hangar-server bench: {error}");
            return ExitCode::from(2);
        }
    };
    let diff = match std::fs::read(diff_file) {
        Ok(diff) => diff,
        Err(error) => {
            eprintln!("hangar-server bench: {}: {error}", diff_file.display());
            return ExitCode::from(2);
        }
    };
    let outcome = with_work_dir(|work| {
        let (case, diff) = (&case, &diff);
        async move {
            let clone = clone_for(case, repos)?;
            grade::run(&clone, case, diff, &grade::paths_under(&work, "grade")).await
        }
    });
    match outcome {
        Ok(results) => {
            let grading = grade::score(&case.tests, &results);
            if json {
                println!("{}", serde_json::to_string(&GradeOutput { status: "ok", grading: &grading }).unwrap_or_default());
            } else {
                print!("{}", grading_text(&grading));
            }
            ExitCode::SUCCESS
        }
        Err(failure) => {
            if json {
                let output = GradeFailure { status: failure.status, error: failure.message.clone() };
                println!("{}", serde_json::to_string(&output).unwrap_or_default());
            }
            eprintln!("hangar-server bench: {}: {}", failure.status, failure.message);
            ExitCode::from(failure.exit)
        }
    }
}

/// `unstable`: ids que o gerador já tirou por mudarem entre duas rodadas da solução; ficam fora da comparação.
pub(crate) fn case_validate(dir: &Path, repos: &[(String, PathBuf)], write: bool, unstable: &[String]) -> ExitCode {
    let (_suite, case) = match load_case_unvalidated(dir) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("hangar-server bench: {error}");
            return ExitCode::from(2);
        }
    };
    let outcome = with_work_dir(|work| {
        let case = &case;
        async move {
            let clone = clone_for(case, repos)?;
            let (start, solution) = grade::validate(&clone, case, &work).await?;
            // Id da solução ausente na partida pode ser teste antigo de um arquivo que deixou de carregar (erro de coleta).
            let before = if solution.keys().any(|id| !start.contains_key(id)) {
                Some(grade::run_before_task(&clone, case, &grade::paths_under(&work, "antes")).await)
            } else {
                None
            };
            Ok((start, solution, before))
        }
    });
    let (start, solution, before) = match outcome {
        Ok(results) => results,
        Err(failure) => {
            eprintln!("hangar-server bench: {}: {}", failure.status, failure.message);
            return ExitCode::from(failure.exit);
        }
    };
    let known = case.tests.new.iter().chain(&case.tests.passing).filter(|entry| grade::wildcard_parts(entry).is_some()).cloned().collect();
    let rule = grade::FamilyRule { known, name_pattern: None };
    let scored_start = match before {
        Some(Ok(before)) => {
            let (scored, existing) = grade::with_tests_before_task(&start, &before);
            if !existing.is_empty() {
                println!("sumiram da partida (erro de coleta?) e já existiam antes da tarefa, contam como já passando: {}", existing.join(", "));
            }
            scored
        }
        Some(Err(error)) => {
            println!("aviso: a nota com os testes de antes da tarefa falhou ({}: {error}); testes antigos do arquivo podem ter virado novos", error.status());
            start.clone()
        }
        None => start.clone(),
    };
    let mut lists = grade::group_families(&scored_start, &solution, &rule);
    for list in [&mut lists.new, &mut lists.passing] {
        list.retain(|entry| !unstable.iter().any(|id| grade::entry_matches(entry, id)));
    }
    print!("{}", validation_text(&start, &solution, &lists));
    if lists.new.is_empty() {
        eprintln!("hangar-server bench: nenhum teste falha na partida e passa com a solução; o caso não tem nota");
        return ExitCode::from(1);
    }
    if write {
        let file = case.dir.join("case.toml");
        return match write_lists(&file, &lists) {
            Ok(()) => {
                println!("listas gravadas em {}", file.display());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("hangar-server bench: {error}");
                ExitCode::from(1)
            }
        };
    }
    let differences = list_differences(&case, &lists);
    if differences.is_empty() {
        println!("listas gravadas conferem");
        ExitCode::SUCCESS
    } else {
        print!("listas gravadas diferem (--write grava as descobertas):\n{differences}");
        ExitCode::from(1)
    }
}

/// Falha de nota pronta para imprimir: o status do registro e a mensagem, com onde ficaram os arquivos.
struct Failure {
    status: &'static str,
    message: String,
    /// 1 na falha da nota; 130 no Ctrl+C.
    exit: u8,
}

/// Fim de um passo numa pasta de trabalho própria; `kept` é a pasta deixada para olhar o log.
pub(crate) enum WorkEnd<T, E> {
    Done(T),
    Failed { error: E, kept: Option<PathBuf> },
    Interrupted { kept: Option<PathBuf> },
}

/// Roda `job` numa pasta temporária própria sob a raiz das cópias. Deu certo, a pasta some; falhou, fica para
/// olhar o log. Ctrl+C larga o `job`: os processos dele caem pelo guarda da árvore.
pub(crate) fn in_work_dir<T, E, F, Fut>(runtime: &tokio::runtime::Runtime, prefix: &str, job: F) -> Result<WorkEnd<T, E>, String>
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let nanos = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |elapsed| elapsed.as_nanos());
    // Em disco, não no `$TMPDIR`: cada cópia leva um ambiente de dependências inteiro, e `/tmp` costuma ser tmpfs.
    let root = bench_root().and_then(|bench| record::work_root(&bench)).map_err(|message| format!("raiz das cópias: {message}"))?;
    let work = root.join(format!("{prefix}-{}-{nanos}", std::process::id()));
    let result = runtime.block_on(async {
        tokio::select! {
            result = job(work.clone()) => Some(result),
            () = runner::interrupted() => None,
        }
    });
    let kept = || work.exists().then(|| work.clone());
    Ok(match result {
        Some(Ok(value)) => {
            let _ = hangar_core::fs::remove_tree(&work);
            WorkEnd::Done(value)
        }
        Some(Err(error)) => WorkEnd::Failed { error, kept: kept() },
        None => WorkEnd::Interrupted { kept: kept() },
    })
}

/// `in_work_dir` com a falha pronta para imprimir: 1 na falha da nota, 130 no Ctrl+C.
fn with_work_dir<T, F, Fut>(job: F) -> Result<T, Failure>
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: Future<Output = Result<T, ExecError>>,
{
    let setup_failure = |message: String| Failure { status: "grade_error", message, exit: 1 };
    let runtime = runtime().map_err(setup_failure)?;
    let kept_text = |kept: Option<PathBuf>| kept.map_or_else(String::new, |dir| format!("\narquivos mantidos em {}", dir.display()));
    match in_work_dir(&runtime, "cli", job).map_err(setup_failure)? {
        WorkEnd::Done(value) => Ok(value),
        WorkEnd::Failed { error, kept } => Err(Failure { status: error.status(), message: format!("{error}{}", kept_text(kept)), exit: 1 }),
        WorkEnd::Interrupted { kept } => Err(Failure { status: "cancelled", message: format!("interrompido pelo Ctrl+C{}", kept_text(kept)), exit: 130 }),
    }
}

/// `~/.hangar/bench`.
pub(crate) fn bench_root() -> Result<PathBuf, String> {
    std::env::home_dir().map(|home| home.join(".hangar").join("bench")).ok_or_else(|| "pasta do usuário desconhecida".to_owned())
}

/// Caminho absoluto, sem o prefixo `\\?\\` do Windows (sai em mensagem e é comparado com o transcript).
pub(crate) fn canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map(hangar_core::fs::without_verbatim).map_err(|error| format!("{}: {error}", path.display()))
}

/// Os casos de `<suíte>/cases`, na ordem do nome; `wanted` vazio = todos.
fn load_cases(suite: &Suite, wanted: &[String]) -> Result<Vec<Case>, String> {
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
fn by_category(cases: Vec<Case>, category: Option<Category>) -> Result<Vec<Case>, String> {
    let Some(category) = category else { return Ok(cases) };
    let chosen: Vec<Case> = cases.into_iter().filter(|case| case.category == Some(category)).collect();
    if chosen.is_empty() {
        return Err(format!("nenhum caso selecionado é da categoria {}", category.as_str()));
    }
    Ok(chosen)
}

/// Os competidores pedidos, na ordem pedida.
pub(crate) fn pick_competitors(file: &Path, wanted: &[String]) -> Result<Vec<Competitor>, String> {
    if wanted.is_empty() {
        return Err("falta --competitors a,b".to_owned());
    }
    let all = Competitor::load_all(file).map_err(|error| error.to_string())?;
    wanted
        .iter()
        .map(|id| {
            all.iter().find(|competitor| competitor.id == *id).cloned().ok_or_else(|| {
                let known: Vec<&str> = all.iter().map(|competitor| competitor.id.as_str()).collect();
                format!("competidor {id:?} não está em {} (há: {})", file.display(), known.join(", "))
            })
        })
        .collect()
}

/// Suíte, casos e competidores do `run` e do `estimate`. `env`: o ambiente do `run`; o competidor cujo harness
/// não o tem é recusado aqui, antes de qualquer cópia ou `setup`.
fn load_selection(parsed: &Args, root: &Path, env: Option<BenchEnv>) -> Result<(Suite, Vec<Case>, Vec<Competitor>), String> {
    let suite_dir = parsed.suite.as_deref().ok_or("falta --suite <dir>")?;
    let suite = Suite::load(&canonical(suite_dir)?).map_err(|error| error.to_string())?;
    let cases = by_category(load_cases(&suite, &parsed.cases)?, parsed.category)?;
    let file = parsed.competitors_file.clone().unwrap_or_else(|| root.join("competitors.toml"));
    let competitors = pick_competitors(&file, &parsed.competitors)?;
    if let Some(env) = env
        && let Some(refusal) = competitors.iter().find_map(|competitor| driver::env_unsupported(env, competitor))
    {
        return Err(refusal);
    }
    Ok((suite, cases, competitors))
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|error| format!("runtime do tokio: {error}"))
}

/// O servidor desta máquina, com endereço e senha de quem chama.
pub(crate) fn connect(server: impl FnOnce() -> Result<(String, String), String>) -> Result<Arc<HttpDriver>, String> {
    server().and_then(|(base, token)| HttpDriver::new(&base, token)).map(Arc::new).map_err(|message| format!("servidor do Hangar: {message}"))
}

fn pairs(cases: &[Case], competitors: &[Competitor]) -> Vec<(String, Competitor)> {
    cases.iter().flat_map(|case| competitors.iter().map(|competitor| (case.id.clone(), competitor.clone()))).collect()
}

fn fail(message: &str) -> ExitCode {
    eprintln!("hangar-server bench: {message}");
    ExitCode::from(2)
}

fn estimate_only(parsed: &Args) -> ExitCode {
    let result = bench_root().and_then(|root| {
        let (_suite, cases, competitors) = load_selection(parsed, &root, None)?;
        let history = estimate::load_history(&root, None);
        Ok(estimate::estimate(&pairs(&cases, &competitors), &history, &Pricing::load(&default_dir()), parsed.repeat.unwrap_or(1)))
    });
    match result {
        Ok(estimate) => {
            print!("{}", estimate::text(&estimate));
            ExitCode::SUCCESS
        }
        Err(message) => fail(&message),
    }
}

fn show_report(run_id: &str, json: bool) -> ExitCode {
    let loaded = bench_root().and_then(|root| report::load(&root.join("runs").join(run_id)));
    let (run, execs, unreadable) = match loaded {
        Ok(loaded) => loaded,
        Err(message) => return fail(&message),
    };
    for line in &unreadable {
        eprintln!("hangar-server bench: aviso: registro fora do placar: {line}");
    }
    let board = report::build(run_id, &run, &execs, unreadable, &Pricing::load(&default_dir()));
    if json {
        match serde_json::to_string(&board) {
            Ok(text) => println!("{text}"),
            Err(error) => return fail(&format!("placar em JSON: {error}")),
        }
    } else {
        print!("{}", report::text(&board));
    }
    ExitCode::SUCCESS
}

/// Clones de `--repo`, absolutos; todo repositório dos casos precisa de um.
fn resolve_repos(given: &[(String, PathBuf)], cases: &[Case]) -> Result<Vec<(String, PathBuf)>, String> {
    let repos: Vec<(String, PathBuf)> = given.iter().map(|(name, clone)| Ok((name.clone(), canonical(clone)?))).collect::<Result<_, String>>()?;
    for case in cases {
        if !repos.iter().any(|(name, _)| *name == case.repo) {
            return Err(ExecError::MissingRepo { repo: case.repo.clone() }.to_string());
        }
    }
    Ok(repos)
}

fn run_new(parsed: &Args, server: impl FnOnce() -> Result<(String, String), String>) -> ExitCode {
    let root = match bench_root() {
        Ok(root) => root,
        Err(message) => return fail(&message),
    };
    let work_root = match record::work_root(&root) {
        Ok(work_root) => work_root,
        Err(message) => return fail(&format!("raiz das cópias: {message}")),
    };
    let env = parsed.env.unwrap_or(BenchEnv::Clean);
    let (suite, cases, competitors) = match load_selection(parsed, &root, Some(env)) {
        Ok(selection) => selection,
        Err(message) => return fail(&message),
    };
    let repos = match resolve_repos(&parsed.repos, &cases) {
        Ok(repos) => repos,
        Err(message) => return fail(&message),
    };
    let pricing = Arc::new(Pricing::load(&default_dir()));
    let repeat = parsed.repeat.unwrap_or(1);
    let estimate = estimate::estimate(&pairs(&cases, &competitors), &estimate::load_history(&root, None), &pricing, repeat);
    print!("{}", estimate::text(&estimate));
    if let Some(reason) = estimate::refusal(&estimate, parsed.max_usd, parsed.allow_unestimated) {
        eprintln!("hangar-server bench: {reason}");
        return ExitCode::from(1);
    }
    let (driver, runtime) = match connect(server).and_then(|driver| Ok((driver, runtime()?))) {
        Ok(pair) => pair,
        Err(message) => return fail(&message),
    };
    runtime.block_on(async move {
        let mut run_id = record::new_run_id();
        while root.join("runs").join(&run_id).exists() {
            run_id = record::new_run_id();
        }
        let paths = RunPaths { root: root.clone(), run_id: run_id.clone(), work_root: work_root.clone() };
        let _lock = match record::RunLock::acquire(&paths.run_dir()) {
            Ok(lock) => lock,
            Err(message) => return fail(&message),
        };
        let (commit, dirty) = runner::suite_commit(&suite.dir).await;
        match (&commit, dirty) {
            (None, _) => eprintln!("hangar-server bench: aviso: a suíte não está num repositório git; o run.json fica sem o commit dela"),
            (Some(_), true) => eprintln!("hangar-server bench: aviso: a suíte tem mudança fora do commit; o run.json marca dirty"),
            _ => {}
        }
        let versions = runner::cli_versions(&runner::harnesses(&competitors)).await;
        let parallel = parsed.parallel.unwrap_or(1);
        let run_file = RunFile {
            format: FORMAT,
            run_id: run_id.clone(),
            created_ts: record::now_ts(),
            suite: SuiteInfo { path: suite.dir.to_string_lossy().into_owned(), commit, dirty },
            cases: cases.iter().map(|case| case.id.clone()).collect(),
            competitors: competitors.iter().map(record::competitor_snapshot).collect(),
            env: env.name(),
            category: parsed.category,
            repos: repos.iter().map(|(name, clone)| (name.clone(), clone.to_string_lossy().into_owned())).collect(),
            parallel,
            repeat,
            keep_copies: parsed.keep_copies,
            work_root: work_root.to_string_lossy().into_owned(),
            versions: versions.clone(),
            estimate: estimate::to_json(&estimate, parsed.max_usd),
        };
        if let Err(error) = run_file.write(&paths.run_file()) {
            return fail(&format!("{}: {error}", paths.run_file().display()));
        }
        eprintln!("hangar-server bench: rodada {run_id} ({} execuções)", cases.len() * competitors.len() * repeat as usize);
        let plan = Arc::new(Plan { paths, suite, cases, competitors, env, repos, parallel, repeat, keep_copies: parsed.keep_copies, versions, timing: Timing::REAL, pricing });
        finish_run(&plan, runner::run(driver, plan.clone(), &BTreeSet::new(), runner::interrupted()).await)
    })
}

fn resume(run_id: &str, parsed: &Args, server: impl FnOnce() -> Result<(String, String), String>) -> ExitCode {
    let root = match bench_root() {
        Ok(root) => root,
        Err(message) => return fail(&message),
    };
    let saved = match record::read_run(&root.join("runs").join(run_id).join("run.json")) {
        Ok(saved) => saved,
        Err(message) => return fail(&message),
    };
    // A rodada continua na raiz em que começou; a gravada antes do campo ganha a de agora.
    let work_root = match saved.work_root.clone().map_or_else(|| record::work_root(&root), Ok) {
        Ok(work_root) => work_root,
        Err(message) => return fail(&format!("raiz das cópias: {message}")),
    };
    let paths = RunPaths { root, run_id: run_id.to_owned(), work_root };
    let loaded = Suite::load(&saved.suite_path).map_err(|error| error.to_string()).and_then(|suite| {
        let cases = load_cases(&suite, &saved.cases)?;
        Ok((suite, cases))
    });
    let (suite, cases) = match loaded {
        Ok(loaded) => loaded,
        Err(message) => return fail(&message),
    };
    // `--repo` da retomada vence o gravado (clone que mudou de lugar).
    let mut given: BTreeMap<String, PathBuf> = saved.repos.iter().cloned().collect();
    given.extend(parsed.repos.iter().cloned());
    let repos = match resolve_repos(&given.into_iter().collect::<Vec<_>>(), &cases) {
        Ok(repos) => repos,
        Err(message) => return fail(&message),
    };
    let Some(env) = driver::parse_env(&saved.env) else { return fail(&format!("run.json: env {:?} desconhecido", saved.env)) };
    let (driver, runtime) = match connect(server).and_then(|driver| Ok((driver, runtime()?))) {
        Ok(pair) => pair,
        Err(message) => return fail(&message),
    };
    runtime.block_on(async move {
        // Antes de ler os eventos e de fechar qualquer sessão: outro processo na mesma rodada é recusado.
        let _lock = match record::RunLock::acquire(&paths.run_dir()) {
            Ok(lock) => lock,
            Err(message) => return fail(&message),
        };
        let events = match record::read_events(&paths.events_file()) {
            Ok(events) => events,
            Err(error) => return fail(&format!("{}: {error}", paths.events_file().display())),
        };
        let (commit, _) = runner::suite_commit(&suite.dir).await;
        if commit != saved.suite_commit {
            eprintln!("hangar-server bench: aviso: a suíte mudou de commit desde o começo da rodada ({:?} → {commit:?})", saved.suite_commit);
        }
        let plan = Arc::new(Plan {
            paths,
            suite,
            cases,
            competitors: saved.competitors,
            env,
            repos,
            parallel: parsed.parallel.unwrap_or(saved.parallel),
            repeat: saved.repeat,
            keep_copies: saved.keep_copies,
            versions: saved.versions,
            timing: Timing::REAL,
            pricing: Arc::new(Pricing::load(&default_dir())),
        });
        let leftovers = runner::close_leftovers(driver.as_ref(), &plan, &events).await;
        for name in &leftovers.closed_late {
            eprintln!("hangar-server bench: a sessão {name}, que tinha ficado aberta, fechou; a cópia dela saiu");
        }
        for name in &leftovers.still_open {
            eprintln!("hangar-server bench: a sessão {name} continua sem fechar; a cópia fica (feche pelo app e rode --resume de novo)");
        }
        let mut skip = events.recorded.clone();
        skip.extend(leftovers.blocked.iter().cloned());
        let missing = runner::plan_execs(&plan).iter().filter(|exec| !skip.contains(&exec.id)).count();
        eprintln!("hangar-server bench: retomando {run_id}: {} com registro, {} a refazer, {} presas", events.recorded.len(), missing, leftovers.blocked.len());
        let outcome = runner::run(driver, plan.clone(), &skip, runner::interrupted()).await;
        warn_lost_events(leftovers.events_lost, &plan.paths.run_id);
        let code = finish_run(&plan, outcome);
        if leftovers.still_open.is_empty() && leftovers.events_lost == 0 { code } else { ExitCode::from(1) }
    })
}

/// Resumo no fim: 0 com tudo registrado; 130 no Ctrl+C; 1 com execução sem registro, sessão que não fechou ou
/// evento perdido.
fn finish_run(plan: &Plan, outcome: std::io::Result<Summary>) -> ExitCode {
    let summary = match outcome {
        Ok(summary) => summary,
        Err(error) => return fail(&format!("{}: {error}", plan.paths.events_file().display())),
    };
    let recorded = summary.results.iter().filter(|result| result.status.is_some()).count();
    println!("rodada {}: {recorded} execução(ões) registrada(s) em {}", plan.paths.run_id, plan.paths.run_dir().display());
    for result in &summary.results {
        let pct = result.pct.map_or_else(String::new, |pct| format!(" {pct:.1}%"));
        println!("  {}  {}{pct}", result.exec_id, result.status.unwrap_or("sem registro"));
    }
    for name in &summary.left_open {
        eprintln!(
            "hangar-server bench: a sessão {name} não fechou e a cópia dela ficou; hangar-server bench run --resume {} fecha a sessão e apaga a cópia",
            plan.paths.run_id
        );
    }
    warn_lost_events(summary.events_lost, &plan.paths.run_id);
    if summary.interrupted {
        eprintln!("hangar-server bench: interrompido; continue com: hangar-server bench run --resume {}", plan.paths.run_id);
    }
    summary.exit_code()
}

/// A retomada se guia pelo `events.jsonl`: sem `recorded` ela refaz a execução, e sem `session_closed` não sabe que
/// sessão fechar.
fn warn_lost_events(lost: usize, run_id: &str) {
    if lost > 0 {
        eprintln!(
            "hangar-server bench: aviso: {lost} evento(s) não gravaram em events.jsonl; o run --resume {run_id} pode refazer execução já registrada ou deixar de fechar sessão"
        );
    }
}

fn clone_for(case: &Case, repos: &[(String, PathBuf)]) -> Result<PathBuf, ExecError> {
    repos
        .iter()
        .find(|(name, _)| *name == case.repo)
        .map(|(_, clone)| clone.clone())
        .ok_or_else(|| ExecError::MissingRepo { repo: case.repo.clone() })
}

fn grading_text(grading: &Grading) -> String {
    let score = &grading.score;
    let mut out = format!(
        "nota {}/{} ({:.1}%), regressões {}, ids ausentes {}\n",
        score.new_ok, score.new_total, score.pct, score.regressions, score.missing_ids
    );
    for id in &grading.failed {
        let _ = writeln!(out, "  falhou  {id}");
    }
    out
}

fn validation_text(start: &Results, solution: &Results, lists: &Lists) -> String {
    let passed = |results: &Results| results.values().filter(|passed| **passed).count();
    let mut out = String::new();
    let _ = writeln!(out, "partida   {} testes no JUnit, {} passaram", start.len(), passed(start));
    let _ = writeln!(out, "solução   {} testes no JUnit, {} passaram", solution.len(), passed(solution));
    let _ = writeln!(out, "novos        {}", lists.new.len());
    let _ = writeln!(out, "já passando  {}", lists.passing.len());
    for id in &lists.broken_with_solution {
        let _ = writeln!(out, "aviso: não passa com a solução: {id}");
    }
    out
}

/// Ids que sobram ou faltam em cada lista gravada, comparada com a descoberta.
fn list_differences(case: &Case, lists: &Lists) -> String {
    let mut out = String::new();
    for (name, saved, found) in [("new", &case.tests.new, &lists.new), ("passing", &case.tests.passing, &lists.passing)] {
        for id in found.iter().filter(|id| !saved.contains(id)) {
            let _ = writeln!(out, "  {name}: falta {id}");
        }
        for id in saved.iter().filter(|id| !found.contains(id)) {
            let _ = writeln!(out, "  {name}: sobra {id}");
        }
    }
    out
}

pub(crate) fn write_lists(file: &Path, lists: &Lists) -> Result<(), ExecError> {
    let text = std::fs::read_to_string(file).map_err(|source| ExecError::Io { path: file.to_owned(), source })?;
    let rewritten = rewrite_tests(&text, &lists.new, &lists.passing).map_err(|detail| ExecError::TestsTable { file: file.to_owned(), detail })?;
    hangar_core::fs::atomic_write(file, rewritten.as_bytes()).map_err(|source| ExecError::Io { path: file.to_owned(), source })
}

/// Troca a tabela `[tests]` (ou acrescenta uma no fim) e confere que o resultado lê as mesmas listas.
/// O resto do arquivo fica como estava; comentário dentro de `[tests]` se perde.
fn rewrite_tests(text: &str, new: &[String], passing: &[String]) -> Result<String, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let is_header = |line: &str| line.trim_start().starts_with('[');
    let start = lines.iter().position(|line| {
        let line = line.trim();
        line == "[tests]" || line.strip_prefix("[tests]").is_some_and(|rest| rest.trim_start().starts_with('#'))
    });
    let block = tests_block(new, passing);
    let rewritten = match start {
        Some(start) => {
            let mut end = lines[start + 1..].iter().position(|line| is_header(line)).map_or(lines.len(), |offset| start + 1 + offset);
            // Comentário e linha em branco logo antes do próximo cabeçalho são dele, não de [tests].
            while end > start + 1 && is_blank_or_comment(lines[end - 1]) {
                end -= 1;
            }
            let separator = if end < lines.len() && !is_blank_or_comment(lines[end]) { "\n" } else { "" };
            format!("{}{block}{separator}{}", lines[..start].concat(), lines[end..].concat())
        }
        None => {
            let defined_elsewhere = lines.iter().any(|line| {
                let line = line.trim_start();
                line.starts_with("tests.") || line.strip_prefix("tests").is_some_and(|rest| rest.trim_start().starts_with('='))
            });
            if defined_elsewhere {
                return Err("tests definido fora de uma tabela".to_owned());
            }
            let joint = if text.is_empty() || text.ends_with("\n\n") { "" } else if text.ends_with('\n') { "\n" } else { "\n\n" };
            format!("{text}{joint}{block}")
        }
    };
    let reread: Case = toml::from_str(&rewritten).map_err(|error| format!("o arquivo regravado não lê: {error}"))?;
    if reread.tests.new != new || reread.tests.passing != passing {
        return Err("as listas relidas não batem com as gravadas".to_owned());
    }
    Ok(rewritten)
}

fn is_blank_or_comment(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#')
}

/// Um id por linha, para o diff do `case.toml` mostrar só o que mudou; o escape de cada um é o do `toml`.
fn tests_block(new: &[String], passing: &[String]) -> String {
    let list = |ids: &[String]| -> String {
        if ids.is_empty() {
            return toml::Value::Array(Vec::new()).to_string();
        }
        let items: String = ids.iter().map(|id| format!("    {},\n", toml::Value::String(id.clone()))).collect();
        format!("[\n{items}]")
    };
    format!("[tests]\nnew = {}\npassing = {}\n", list(new), list(passing))
}

fn summary(suite: &Suite, case: &Case) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "caso {} válido (suíte {:?})", case.id, suite.name);
    let _ = writeln!(out, "  commit       {} (repo {})", case.short_commit(), case.repo);
    let _ = writeln!(out, "  categoria    {}", case.category.map_or("nenhuma", Category::as_str));
    let _ = writeln!(out, "  escondidos   {}{}", case.hidden.len(), file_list(&case.hidden));
    let _ = writeln!(out, "  auxiliares   {}{}", case.helpers.len(), file_list(&case.helpers));
    let _ = writeln!(out, "  novos        {}", case.tests.new.len());
    let _ = writeln!(out, "  já passando  {}", case.tests.passing.len());
    out
}

fn file_list(files: &[PathBuf]) -> String {
    if files.is_empty() {
        return String::new();
    }
    let names: Vec<String> = files.iter().map(|file| file.display().to_string()).collect();
    format!(": {}", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: &str = "format = 1\nid = \"CASE-1\"\nrepo = \"app\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\n";
    const GRADE: &str = "[grade]\ncommand = \"pytest --junitxml={junit}\"\n";
    const CASE: &str = concat!(
        "format = 1\nid = \"CASE-1\"\nrepo = \"app\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\n",
        "[grade]\ncommand = \"pytest --junitxml={junit}\"\n",
    );

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn summary_lists_files_and_counts() {
        let suite: Suite = toml::from_str("format = 1\nname = \"s\"\n[repos.app]\n").unwrap();
        let mut case: Case = toml::from_str(concat!(
            "format = 1\nid = \"CASE-1\"\nrepo = \"app\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\n",
            "[grade]\ncommand = \"pytest --junitxml={junit}\"\n[tests]\nnew = [\"a::b\", \"a::c\"]\npassing = [\"a::d\"]\n",
        ))
        .unwrap();
        case.hidden = vec![PathBuf::from("tests").join("test_x.py")];
        assert!(summary(&suite, &case).contains("  categoria    nenhuma\n"), "{}", summary(&suite, &case));
        case.category = Some(Category::Back);
        let text = summary(&suite, &case);
        assert!(text.contains("  categoria    back\n"), "{text}");
        assert!(text.contains("commit       0123456789ab (repo app)"), "{text}");
        assert!(text.contains("escondidos   1: tests"), "{text}");
        assert!(text.contains("auxiliares   0\n"), "{text}");
        assert!(text.contains("novos        2\n") && text.contains("já passando  1\n"), "{text}");
    }

    #[test]
    fn tests_table_is_appended_when_missing() {
        let text = rewrite_tests(CASE, &ids(&["t::a[x\"y]", "t::b[\r\u{7f}]"]), &[]).unwrap();
        assert!(text.starts_with(CASE), "{text}");
        // Aspas duplas viram string literal; CR e DEL saem escapados, e a releitura confere os dois.
        assert!(text.ends_with("\n[tests]\nnew = [\n    't::a[x\"y]',\n    \"t::b[\\r\\u007F]\",\n]\npassing = []\n"), "{text}");
    }

    #[test]
    fn tests_table_is_replaced_and_what_follows_stays() {
        let original = format!("{TOP}[tests]\nnew = [\"velho\"]\npassing = [\n  \"p\",\n]\n\n{GRADE}");
        let text = rewrite_tests(&original, &ids(&["n1", "n2"]), &ids(&["p"])).unwrap();
        assert_eq!(text, format!("{TOP}[tests]\nnew = [\n    \"n1\",\n    \"n2\",\n]\npassing = [\n    \"p\",\n]\n\n{GRADE}"));
    }

    #[test]
    fn comment_before_the_next_table_stays_with_it() {
        let original = format!("{TOP}[tests]\nnew = [\"velho\"]\n\n# nota\n{GRADE}");
        let text = rewrite_tests(&original, &ids(&["n"]), &[]).unwrap();
        assert_eq!(text, format!("{TOP}[tests]\nnew = [\n    \"n\",\n]\npassing = []\n\n# nota\n{GRADE}"));
    }

    #[test]
    fn rewritten_file_that_no_longer_reads_is_refused() {
        // `[extra]` não existe no formato: a releitura acusa em vez de gravar.
        let error = rewrite_tests(&format!("{CASE}[extra]\n"), &ids(&["n"]), &[]).unwrap_err();
        assert!(error.contains("não lê"), "{error}");
    }

    #[test]
    fn dotted_tests_key_is_not_rewritten() {
        let error = rewrite_tests(&format!("tests.new = [\"a\"]\n{CASE}"), &ids(&["n"]), &[]).unwrap_err();
        assert!(error.contains("fora de uma tabela"), "{error}");
    }

    #[test]
    fn write_needs_validate_and_repo_needs_name_and_clone() {
        let args = |list: &[&str]| Args::parse(&ids(list));
        assert!(args(&["case", "check", "x", "--write"]).unwrap_err().contains("--validate"));
        assert!(args(&["grade", "x", "--repo", "app"]).unwrap_err().contains("<nome>=<clone>"));
        let parsed = args(&["grade", "x", "--diff", "d.patch", "--repo", "app=/c", "--json"]).unwrap();
        assert_eq!(parsed.repos, [("app".to_owned(), PathBuf::from("/c"))]);
        assert!(parsed.json && parsed.diff == Some(PathBuf::from("d.patch")));
    }

    #[test]
    fn run_flags_parse_and_stay_out_of_the_other_commands() {
        let parsed = Args::parse(&ids(&["run", "--suite", "/s", "--competitors", "a, b,", "--cases", "X", "--env", "user",
            "--parallel", "2", "--repeat", "3", "--max-usd", "3.5", "--allow-unestimated", "--keep-copies"])).unwrap();
        assert_eq!(parsed.repeat, Some(3));
        assert!(Args::parse(&ids(&["run", "--repeat", "0"])).unwrap_err().contains("maior que 0"));
        assert_eq!((parsed.competitors.as_slice(), parsed.cases.as_slice()), (ids(&["a", "b"]).as_slice(), ids(&["X"]).as_slice()));
        assert_eq!((parsed.env, parsed.parallel, parsed.max_usd), (Some(BenchEnv::User), Some(2), Some(3.5)));
        assert!(parsed.allow_unestimated && parsed.keep_copies && parsed.run_flag_used());
        assert!(Args::parse(&ids(&["run", "--env", "sujo"])).unwrap_err().contains("clean, user ou user_no_memory"));
        assert_eq!(Args::parse(&ids(&["run", "--env", "user_no_memory"])).unwrap().env, Some(BenchEnv::UserNoMemory));
        assert!(Args::parse(&ids(&["run", "--parallel", "0"])).unwrap_err().contains("maior que 0"));
        assert!(!Args::parse(&ids(&["grade", "x", "--repo", "a=/c"])).unwrap().run_flag_used());
    }

    #[test]
    fn category_parses_filters_and_stays_out_of_resume() {
        let parsed = Args::parse(&ids(&["run", "--category", "front"])).unwrap();
        assert_eq!(parsed.category, Some(Category::Front));
        assert!(parsed.run_flag_used());
        assert!(Args::parse(&ids(&["run", "--category", "meio"])).unwrap_err().contains("use back ou front"));
        let case = |id: &str, category: Option<Category>| {
            let mut case: Case = toml::from_str(CASE).unwrap();
            case.id = id.into();
            case.category = category;
            case
        };
        let cases = vec![case("A", Some(Category::Back)), case("B", Some(Category::Front)), case("C", None)];
        let ids_of = |cases: Vec<Case>| cases.into_iter().map(|case| case.id).collect::<Vec<_>>();
        assert_eq!(ids_of(by_category(cases.clone(), None).unwrap()), ["A", "B", "C"]);
        assert_eq!(ids_of(by_category(cases, Some(Category::Back)).unwrap()), ["A"]);
        let error = by_category(vec![case("C", None)], Some(Category::Front)).unwrap_err();
        assert!(error.contains("nenhum caso") && error.contains("front"), "{error}");
        assert_eq!(cli(&ids(&["run", "--resume", "r1", "--category", "back"]), || Err("sem servidor".into())), ExitCode::from(2));
        assert_eq!(cli(&ids(&["report", "r1", "--category", "back"]), || Err("sem servidor".into())), ExitCode::from(2));
    }

    #[test]
    fn missing_repo_names_the_one_the_case_needs() {
        let case: Case = toml::from_str(CASE).unwrap();
        let error = clone_for(&case, &[("web".to_owned(), PathBuf::from("/c"))]).unwrap_err();
        assert_eq!(error.to_string(), "falta --repo app=<clone>: o caso usa o repositório \"app\"");
    }

    #[test]
    fn grading_text_matches_the_proof() {
        let grading = Grading {
            score: grade::Score { new_ok: 0, new_total: 2, pct: 0.0, regressions: 0, missing_ids: 0 },
            failed: ids(&["t::a", "t::b"]),
        };
        assert_eq!(grading_text(&grading), "nota 0/2 (0.0%), regressões 0, ids ausentes 0\n  falhou  t::a\n  falhou  t::b\n");
    }
}
