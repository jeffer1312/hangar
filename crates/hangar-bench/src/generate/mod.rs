//! `hangar-server bench gen`: gera casos da bancada a partir do histórico de um clone git, como rascunhos em
//! `<suíte>/drafts/` que a revisão humana aprova ou descarta. O formato está em `docs/bench/gerador.md`.
mod config;
mod draft;
mod interface;
mod review;
mod scan;
mod statement;
#[cfg(all(test, unix))]
mod toy_tests;
pub(crate) mod write;

pub(crate) use config::suite_at as config_suite_at;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hangar_costs::pricing::{Pricing, default_dir};

use self::config::{Generator, RepoConfig};
use self::scan::{Naming, Range, Scan};
use crate::cli::WorkEnd;
use crate::suite::{Category, Suite, load_case, load_case_unvalidated};

const USAGE: &str = "hangar-server bench gen scan --suite <dir> --repo <nome>=<clone> [--since <data>] [--until <data>] [--json]\n\\
hangar-server bench gen draft --suite <dir> --repo <nome>=<clone> (--commits a,b | --limit N) [--since <data>] [--until <data>]\n\\
hangar-server bench gen interface <rascunho> --repo <nome>=<clone> --competitor <id> [--competitors-file <arquivo>] [--yes]\n\\
hangar-server bench gen list --suite <dir>\n\\
hangar-server bench gen approve <rascunho> --repo <nome>=<clone> [--category back|front]\n\\
hangar-server bench gen discard <rascunho> [--reason <texto>]\n\\
  scan: mudanças da linha principal que viram caso (teste e código juntos, dentro dos limites do generator.toml)\n\\
  draft: monta e valida os rascunhos em <suíte>/drafts/, um por vez (só fica o que passa na validação)\n\\
  interface: interface esperada por uma sessão do Hangar; sem --yes, só mostra a estimativa de custo\n\\
  approve: valida de novo (case check --validate) e move para <suíte>/cases/\n\\
  discard: apaga o rascunho e lembra o commit em drafts/discarded.toml";

#[derive(Debug, Default)]
struct Args {
    positional: Vec<String>,
    suite: Option<PathBuf>,
    repo: Option<(String, PathBuf)>,
    range: Range,
    limit: Option<usize>,
    commits: Vec<String>,
    json: bool,
    competitor: Option<String>,
    competitors_file: Option<PathBuf>,
    yes: bool,
    category: Option<Category>,
    reason: Option<String>,
}

impl Args {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            let mut value = |flag: &str| rest.next().cloned().ok_or_else(|| format!("{flag} precisa de um valor"));
            match arg.as_str() {
                "--suite" => parsed.suite = Some(PathBuf::from(value("--suite")?)),
                "--repo" => {
                    if parsed.repo.is_some() {
                        return Err("--repo repetido: o gerador lê um repositório por vez".to_owned());
                    }
                    parsed.repo = Some(crate::cli::parse_repo(&value("--repo")?)?);
                }
                "--since" => parsed.range.since = Some(value("--since")?),
                "--until" => parsed.range.until = Some(value("--until")?),
                "--limit" => {
                    let text = value("--limit")?;
                    parsed.limit = Some(text.parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("--limit {text:?}: use um inteiro maior que 0"))?);
                }
                "--commits" => parsed.commits = crate::cli::list(&value("--commits")?),
                "--competitor" => parsed.competitor = Some(value("--competitor")?),
                "--competitors-file" => parsed.competitors_file = Some(PathBuf::from(value("--competitors-file")?)),
                "--category" => {
                    let text = value("--category")?;
                    parsed.category = Some(Category::parse(&text).ok_or_else(|| format!("--category {text:?}: use back ou front"))?);
                }
                "--reason" => parsed.reason = Some(value("--reason")?),
                "--json" => parsed.json = true,
                "--yes" => parsed.yes = true,
                flag if flag.starts_with("--") => return Err(format!("opção desconhecida {flag}")),
                word => parsed.positional.push(word.to_owned()),
            }
        }
        Ok(parsed)
    }
}

/// `server`: endereço e senha do servidor desta máquina; só a `interface` abre sessão.
pub(crate) fn cli(args: &[String], server: impl FnOnce() -> Result<(String, String), String>) -> ExitCode {
    if args.iter().any(|arg| matches!(arg.as_str(), "--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let parsed = match Args::parse(args) {
        Ok(parsed) => parsed,
        Err(message) => return usage_error(&message),
    };
    let words: Vec<&str> = parsed.positional.iter().map(String::as_str).collect();
    let outcome = match words.as_slice() {
        ["scan"] => scan_command(&parsed),
        ["draft"] => draft_command(&parsed),
        ["interface", dir] => interface_command(Path::new(dir), &parsed, server),
        ["list"] => parsed.suite.as_deref().ok_or_else(|| "falta --suite <dir>".to_owned()).and_then(config::suite_at).map(|suite| {
            print!("{}", review::list_text(&suite));
            ExitCode::SUCCESS
        }),
        ["approve", dir] => approve_command(Path::new(dir), &parsed),
        ["discard", dir] => discard_command(Path::new(dir), parsed.reason.clone()),
        _ => return usage_error("comando inválido"),
    };
    outcome.unwrap_or_else(|message| {
        eprintln!("hangar-server bench gen: {message}");
        ExitCode::from(2)
    })
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("hangar-server bench gen: {message}\n{USAGE}");
    ExitCode::from(2)
}

/// Suíte, `generator.toml` e o repositório de `--repo`.
fn load_repo(parsed: &Args) -> Result<(Suite, Generator, String, PathBuf), String> {
    let suite = config::suite_at(parsed.suite.as_deref().ok_or("falta --suite <dir>")?)?;
    let generator = Generator::load(&suite)?;
    let (name, clone) = parsed.repo.clone().ok_or("falta --repo <nome>=<clone>")?;
    if !generator.repos.contains_key(&name) {
        let known = generator.repos.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
        return Err(format!("repo {name} não está no {} (há: {known})", config::FILE));
    }
    // Absoluto: o comando de enunciado roda na pasta da suíte e recebe o clone em BENCH_REPO_DIR.
    let clone = crate::cli::canonical(&clone)?;
    Ok((suite, generator, name, clone))
}

fn run_scan(suite: &Suite, generator: &Generator, name: &str, clone: &Path, range: &Range, wanted: Option<&[String]>) -> Result<Scan, String> {
    let repo: &RepoConfig = &generator.repos[name];
    let naming = Naming { repo_name: name, pattern: repo.id_pattern.as_ref(), prefix_repo: generator.repos.len() > 1 };
    let known = review::known(suite)?;
    crate::cli::runtime()?.block_on(scan::scan(clone, repo, &naming, &known, range, wanted))
}

fn scan_command(parsed: &Args) -> Result<ExitCode, String> {
    let (suite, generator, name, clone) = load_repo(parsed)?;
    let scan = run_scan(&suite, &generator, &name, &clone, &parsed.range, None)?;
    if parsed.json {
        println!("{}", serde_json::to_string_pretty(&scan).map_err(|error| error.to_string())?);
    } else {
        print!("{}", scan_text(&scan));
    }
    Ok(ExitCode::SUCCESS)
}

fn day(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0).map_or_else(String::new, |date| date.format("%Y-%m-%d").to_string())
}

fn scan_text(scan: &Scan) -> String {
    let mut out = String::new();
    let _ = write!(out, "ponta {} {} ({})", scan.branch, scan.tip.get(..12).unwrap_or(&scan.tip), day(scan.tip_date));
    match scan.behind {
        Some(behind) if behind > 0 => {
            let _ = writeln!(out, "; origin/{} tem {behind} commit(s) a mais: rode git fetch e atualize a branch", scan.branch);
        }
        _ => out.push('\n'),
    }
    let _ = writeln!(out, "candidatos ({}):", scan.candidates().count());
    for candidate in scan.candidates() {
        let category = candidate.category.map_or("-", Category::as_str);
        let _ = writeln!(
            out,
            "  {}  {}  {}  {category}  testes {}  aux {}  código {}  linhas {}  {}",
            candidate.id,
            &candidate.commit[..12],
            day(candidate.date),
            candidate.tests.len(),
            candidate.helpers.len(),
            candidate.code.len(),
            candidate.lines,
            candidate.subject
        );
        for warning in &candidate.warnings {
            let _ = writeln!(out, "      aviso: {warning}");
        }
    }
    let _ = writeln!(out, "descartados ({}):", scan.skipped().count());
    for item in scan.skipped() {
        let _ = writeln!(out, "  {}  {}  {}  ({})", &item.commit[..12], day(item.date), item.subject, item.reason);
    }
    out
}

/// O motivo do descarte com a pasta deixada para olhar o log.
fn with_kept(message: String, kept: Option<PathBuf>) -> String {
    kept.map_or_else(|| message.clone(), |dir| format!("{message} (arquivos mantidos em {})", dir.display()))
}

fn draft_command(parsed: &Args) -> Result<ExitCode, String> {
    if parsed.commits.is_empty() && parsed.limit.is_none() {
        return Err("diga quais: --commits a,b (id ou SHA do scan) ou --limit N (os N mais novos)".to_owned());
    }
    let (suite, generator, name, clone) = load_repo(parsed)?;
    let wanted = (!parsed.commits.is_empty()).then_some(parsed.commits.as_slice());
    let scan = run_scan(&suite, &generator, &name, &clone, &parsed.range, wanted)?;
    let mut chosen = Vec::new();
    let mut unresolved = 0;
    for wanted in &parsed.commits {
        let matches = |id: &str, commit: &str| id == wanted || (wanted.len() >= 7 && commit.starts_with(wanted.as_str()));
        // O mesmo id em dois commits (um revert que cita o PR, por exemplo): vale o que vira caso.
        if let Some(candidate) = scan.candidates().find(|candidate| matches(&candidate.id, &candidate.commit)) {
            chosen.push(candidate.clone());
        } else if let Some(skipped) = scan.skipped().find(|skipped| matches(&skipped.id, &skipped.commit)) {
            unresolved += 1;
            eprintln!("hangar-server bench gen: {wanted} não vira caso: {}", skipped.reason);
        } else {
            unresolved += 1;
            eprintln!("hangar-server bench gen: {wanted} não está na linha principal do período");
        }
    }
    if parsed.commits.is_empty() {
        chosen = scan.candidates().cloned().collect();
    }
    chosen.truncate(parsed.limit.unwrap_or(usize::MAX));
    let repo = &generator.repos[&name];
    let runtime = crate::cli::runtime()?;
    std::fs::create_dir_all(draft::drafts_dir(&suite)).map_err(|error| error.to_string())?;
    let (mut made, mut dropped) = (0, 0);
    for candidate in &chosen {
        println!("== {} ({})", candidate.id, &candidate.commit[..12]);
        let job = |work: PathBuf| {
            let (suite, clone, name) = (&suite, &clone, &name);
            async move { draft::draft(suite, name, repo, clone, candidate, &work).await }
        };
        match crate::cli::in_work_dir(&runtime, "gen", job)? {
            WorkEnd::Done((id, info)) => {
                made += 1;
                println!("   rascunho drafts/{id}: novos {}, já passando {}", info.new, info.passing);
                for warning in &info.warnings {
                    println!("   aviso: {warning}");
                }
            }
            WorkEnd::Interrupted { kept } => {
                eprintln!("hangar-server bench gen: {}", with_kept("interrompido pelo Ctrl+C".to_owned(), kept));
                return Ok(ExitCode::from(130));
            }
            WorkEnd::Failed { error, kept } => {
                dropped += 1;
                println!("   descartado: {}", with_kept(error, kept));
            }
        }
    }
    println!("{made} rascunho(s), {dropped} descartado(s), {unresolved} pedido(s) que não viram caso");
    // Pedido que não virou rascunho é falha para quem encadeia o draft; o scan sem caso nenhum também.
    Ok(if unresolved > 0 || (made == 0 && !chosen.is_empty()) { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn draft_dir(dir: &Path) -> Result<(Suite, crate::suite::Case), String> {
    let loaded = load_case_unvalidated(dir).map_err(|error| error.to_string())?;
    if loaded.1.dir.parent().and_then(Path::file_name).is_none_or(|parent| parent != "drafts") {
        return Err(format!("{} não é um rascunho (a pasta fica em <suíte>/drafts/)", dir.display()));
    }
    Ok(loaded)
}

fn interface_command(dir: &Path, parsed: &Args, server: impl FnOnce() -> Result<(String, String), String>) -> Result<ExitCode, String> {
    let (suite, case) = draft_dir(dir)?;
    let mut info = draft::read_info(&case.dir)?;
    let wanted = parsed.competitor.as_deref().ok_or("falta --competitor <id> (do competitors.toml)")?;
    let file = parsed.competitors_file.clone().map_or_else(|| crate::cli::bench_root().map(|root| root.join("competitors.toml")), Ok)?;
    let competitor = crate::cli::pick_competitors(&file, std::slice::from_ref(&wanted.to_owned()))?.remove(0);
    if let Some(refusal) = crate::driver::env_unsupported(crate::driver::BenchEnv::Clean, &competitor) {
        return Err(refusal);
    }
    let pricing = Pricing::load(&default_dir());
    let patch_file = case.solution_patch();
    let patch = std::fs::metadata(&patch_file).map_err(|error| format!("{}: {error}", patch_file.display()))?;
    let patch = usize::try_from(patch.len()).unwrap_or(usize::MAX);
    let mut estimate = match interface::minimum_usd(&case, patch, &competitor.model, &pricing) {
        Some(usd) => format!("estimativa mínima: US$ {usd:.2} (testes escondidos, diff da solução e pedido lidos uma vez, mais 2.000 tokens de resposta, pela tabela de custos; leitura repetida fica de fora)"),
        None => format!("estimativa mínima: sem preço para {} na tabela de custos", competitor.model),
    };
    if let Some((mean, count)) = interface::previous_mean(&suite) {
        let _ = write!(estimate, "\ncusto real médio das interfaces anteriores: US$ {mean:.2} ({count} rascunho(s))");
    }
    println!("{estimate}");
    if !parsed.yes {
        println!("para rodar, repita com --yes");
        return Ok(ExitCode::SUCCESS);
    }
    let (_, clone) = parsed.repo.clone().filter(|(name, _)| *name == case.repo).ok_or_else(|| format!("falta --repo {}=<clone>", case.repo))?;
    let driver = crate::cli::connect(server)?;
    let runtime = crate::cli::runtime()?;
    let forbidden = suite.forbidden_in_prompt.clone();
    let (driver_ref, case_ref, info_ref, competitor, pricing, clone, forbidden) = (driver.as_ref(), &case, &mut info, &competitor, &pricing, &clone, &forbidden);
    let job = move |work: PathBuf| async move { interface::generate(driver_ref, clone, case_ref, info_ref, competitor, pricing, forbidden, &work).await };
    match crate::cli::in_work_dir(&runtime, "gen", job)? {
        WorkEnd::Done(()) => {}
        WorkEnd::Failed { error, kept } => return Err(with_kept(error, kept)),
        WorkEnd::Interrupted { kept } => {
            // A espera foi largada no meio: a sessão seguiria trabalhando e gastando cota.
            let _ = runtime.block_on(crate::driver::Driver::close(driver.as_ref(), &interface::session_name(&case)));
            eprintln!("hangar-server bench gen: {}", with_kept("interrompido pelo Ctrl+C; a sessão da interface foi fechada".to_owned(), kept));
            return Ok(ExitCode::from(130));
        }
    }
    let cost = match info.interface.as_ref() {
        Some(interface) => match (interface.cost_usd, &interface.cost_error) {
            (Some(usd), _) => format!("US$ {usd:.2}"),
            (None, Some(error)) => format!("custo desconhecido: {error}"),
            (None, None) => "custo desconhecido: a tabela não tem o preço do modelo".to_owned(),
        },
        None => "custo desconhecido".to_owned(),
    };
    println!("interface gravada em {} ({cost}); revise antes de aprovar", case.dir.join("interface.md").display());
    Ok(ExitCode::SUCCESS)
}

fn approve_command(dir: &Path, parsed: &Args) -> Result<ExitCode, String> {
    let (suite, case) = draft_dir(dir)?;
    let info = draft::read_info(&case.dir)?;
    let repos: Vec<(String, PathBuf)> = parsed.repo.clone().into_iter().collect();
    let validated = crate::cli::case_validate(&case.dir, &repos, false, &info.unstable);
    if validated != ExitCode::SUCCESS {
        eprintln!("hangar-server bench gen: o rascunho não passou na validação e continua em drafts/");
        return Ok(validated);
    }
    if let Some(category) = parsed.category {
        review::set_category(&case.dir, category)?;
    }
    load_case(&case.dir).map_err(|error| error.to_string())?;
    let target = review::promote(&suite, &case.dir)?;
    println!("aprovado: {}", target.display());
    Ok(ExitCode::SUCCESS)
}

fn discard_command(dir: &Path, reason: Option<String>) -> Result<ExitCode, String> {
    let (suite, case) = draft_dir(dir)?;
    let id = review::discard(&suite, &case.dir, reason)?;
    println!("descartado: {id} (o scan não o propõe de novo)");
    Ok(ExitCode::SUCCESS)
}
