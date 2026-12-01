//! O plano de orquestração: o `## Projeto`, o `plan-check` e o carimbo `Preparado:`.
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use hangar_core::orq_codec::integers::{Integer, literal_integer};
use hangar_core::pycompat::py;

use super::args::Parsed;
use super::{Failure, Report, check, read, run};

/// Chave interna e o rótulo da linha no `## Projeto`, na ordem em que o `plan-check` as cobra.
const KEYS: [(&str, &str); 6] = [
    ("checagens", "Checagens"),
    ("integracao", "Integração"),
    ("prova", "Prova"),
    ("paralelo", "Paralelo"),
    ("correcao", "Correção pelo revisor"),
    ("revisao", "Revisão"),
];

/// A linha inteira, com a quebra: tirá-la devolve o texto que entrou no hash.
pub(crate) static PREPARADO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Preparado: .* · sha ([0-9a-f]{12})[ \t]*(?:\n|$)").expect("regex fixa"));
static COMMAND: LazyLock<Regex> = LazyLock::new(|| Regex::new("`([^`]+)`").expect("regex fixa"));
static PROVA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:(nenhuma|por-task|manual)|lote\((\d+)\))\z").expect("regex fixa"));
static PARALELO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:sequencial|at[eé] (\d+))\z").expect("regex fixa"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("regex fixa"));
static BLANK_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new("\n{3,}").expect("regex fixa"));

/// O `## Projeto`: linha ausente fica `None`, para o `plan-check` dizer qual falta.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Project {
    pub(crate) checagens: Option<Vec<String>>,
    pub(crate) integracao: Option<Vec<String>>,
    /// `nenhuma`, `por-task`, `manual` ou `lote` com o N; `?` quando a linha não se lê.
    pub(crate) prova: Option<(String, Integer)>,
    /// 1 em `sequencial`; 0 quando a linha não se lê.
    pub(crate) paralelo: Option<Integer>,
    pub(crate) correcao: Option<Integer>,
    pub(crate) revisao: Option<String>,
}

pub(crate) fn project(text: &str) -> Project {
    let mut raw: HashMap<String, String> = HashMap::new();
    for line in crate::plan::section(text, "Projeto") {
        if let Some((key, value)) = line.split_once(':') {
            raw.insert(py::strip(key).to_lowercase(), py::strip(value).to_owned());
        }
    }
    let mut out = Project::default();
    for (key, label) in KEYS {
        let Some(value) = raw.get(&label.to_lowercase()) else { continue };
        match key {
            "checagens" => out.checagens = Some(commands(value)),
            "integracao" => out.integracao = Some(commands(value)),
            "prova" => {
                out.prova = Some(match PROVA.captures(value) {
                    Some(m) => match (m.get(1), m.get(2).and_then(|n| literal_integer(n.as_str()))) {
                        (Some(kind), _) => (kind.as_str().to_owned(), zero()),
                        (None, Some(n)) => ("lote".to_owned(), n),
                        (None, None) => ("?".to_owned(), zero()),
                    },
                    None => ("?".to_owned(), zero()),
                });
            }
            "paralelo" => {
                out.paralelo = Some(match PARALELO.captures(value) {
                    Some(m) => m.get(1).map_or(Some(Integer(1.into())), |n| literal_integer(n.as_str())).unwrap_or_else(zero),
                    None => zero(),
                });
            }
            "revisao" => {
                let kind = match value.as_str() {
                    "subagente" => "subagente",
                    "sessão" | "sessao" => "sessao",
                    _ => "?",
                };
                out.revisao = Some(kind.to_owned());
            }
            _ => {
                out.correcao = Some(NUMBER.find(value).and_then(|n| literal_integer(n.as_str())).unwrap_or_else(zero));
            }
        }
    }
    out
}

fn commands(value: &str) -> Vec<String> {
    COMMAND.captures_iter(value).map(|c| c[1].to_owned()).collect()
}

fn zero() -> Integer {
    Integer(0.into())
}

fn positive(n: Option<&Integer>) -> Option<&Integer> {
    n.filter(|n| n.0 != 0.into())
}

/// O texto do plano, com as quebras do modo texto do Python.
pub(crate) fn plan_text(path: &str) -> Result<String, Failure> {
    match fs::read(run::expand_user(path)) {
        Ok(raw) => {
            let text = String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?;
            Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Failure::Orq(format!("plan not found: {path}"))),
        Err(error) => Err(error.into()),
    }
}

/// Execução de antes dos planos carimbados não tem `plan`: as travas do plano ficam desligadas.
pub(crate) fn plan_of(d: &Path) -> Result<Project, Failure> {
    let config = run::config(d)?;
    match config.get("plan").filter(|p| crate::truthy(p)) {
        Some(plan) => Ok(project(&plan_text(&py::py_str(plan))?)),
        None => Ok(Project::default()),
    }
}

pub(crate) fn plan_check(parsed: &Parsed) -> Result<Report, Failure> {
    parsed.require(&["repo"])?;
    let path = run::resolve(&run::expand_user(parsed.positional(0)));
    let text = plan_text(&path.to_string_lossy())?;
    let repo = run::resolve(&run::expand_user(parsed.required("repo")?));
    let mut problems = structure_problems(&text, &path, &repo);
    let pj = project(&text);
    let plan_dir = path.parent().unwrap_or(&path);
    for (i, line) in pj.checagens.iter().flatten().enumerate() {
        let log = plan_dir.join(format!("plan-check-{}.log", i + 1));
        let (ok, why) = check::run_checks(&repo, std::slice::from_ref(line), &log)?;
        if !ok {
            problems.push(why);
        }
    }
    if !problems.is_empty() {
        return Ok(Report::line(problems.join("\n")).with_code(1));
    }
    let mut report = Report::line("plan-check ok");
    if parsed.flag("stamp") {
        let stamped = stamp(&text, &pj, &chrono::Local::now().format("%Y-%m-%d").to_string());
        fs::write(&path, &stamped.text)?;
        report.out.push_str(&format!("{}\n", py::strip(&stamped.line)));
    }
    Ok(report)
}

/// Tudo o que o `plan-check` cobra antes de rodar as checagens.
fn structure_problems(text: &str, path: &Path, repo: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let pj = project(text);
    let section = crate::plan::section(text, "Projeto");
    if section.is_empty() {
        problems.push("missing section: ## Projeto".to_owned());
    }
    let present = [
        pj.checagens.is_some(),
        pj.integracao.is_some(),
        pj.prova.is_some(),
        pj.paralelo.is_some(),
        pj.correcao.is_some(),
        pj.revisao.is_some(),
    ];
    for ((_, label), present) in KEYS.iter().zip(present) {
        if !present {
            problems.push(format!("## Projeto: missing line '{label}:'"));
        }
    }
    if pj.prova.as_ref().is_some_and(|(kind, _)| kind == "?") {
        problems.push("## Projeto: Prova must be nenhuma | por-task | manual | lote(N)".to_owned());
    }
    if pj.paralelo.as_ref().is_some_and(|n| n.0 == 0.into()) {
        problems.push("## Projeto: Paralelo must be sequencial | até N".to_owned());
    }
    if pj.revisao.as_deref() == Some("?") {
        problems.push("## Projeto: Revisão must be subagente | sessão".to_owned());
    }
    // Comando sem crase não vira comando: desligaria a checagem calado.
    for line in &section {
        if let Some((key, value)) = line.split_once(':') {
            let label = py::strip(key);
            if matches!(label.to_lowercase().as_str(), "checagens" | "integração")
                && !matches!(py::strip(value), "—" | "-")
                && !COMMAND.is_match(value)
            {
                problems.push(format!("## Projeto: {label} has no `command`"));
            }
        }
    }
    let tasks = crate::plan::tasks(text);
    if tasks.is_empty() {
        problems.push("missing table: ## Tasks with columns #, Files, Verification, Wave, Roteiro".to_owned());
    }
    let mut waves: BTreeMap<String, usize> = BTreeMap::new();
    let plan_dir = path.parent().unwrap_or(path);
    for t in &tasks {
        let n = py::py_str(&t["n"]);
        let files = crate::array(&t["files"]);
        if files.is_empty() {
            problems.push(format!("T{n}: no Files"));
        }
        for f in files.iter().map(crate::text) {
            let target = repo.join(f);
            if !target.exists() && !target.parent().is_some_and(Path::is_dir) {
                problems.push(format!("T{n}: neither the file nor its directory exists: {f}"));
            }
        }
        if crate::text(&t["verification"]).is_empty() {
            problems.push(format!("T{n}: no Verification"));
        }
        let wave = crate::text(&t["wave"]);
        if is_digit(wave) {
            *waves.entry(wave.to_owned()).or_default() += 1;
        } else {
            let shown = if wave.is_empty() { "(empty)" } else { wave };
            problems.push(format!("T{n}: Wave is not a number: {shown}"));
        }
        let roteiro = crate::text(&t["roteiro"]);
        if !roteiro.is_empty() {
            if pj.prova.as_ref().is_some_and(|(kind, _)| kind == "nenhuma") {
                problems.push(format!("T{n}: roteiro given but Prova: nenhuma"));
            } else if !plan_dir.join(roteiro).exists() && !Path::new(roteiro).exists() {
                problems.push(format!("T{n}: roteiro not found: {roteiro}"));
            }
        }
    }
    if let Some(allowed) = positive(pj.paralelo.as_ref()) {
        for (wave, count) in &waves {
            if Integer((*count).into()) > *allowed {
                problems.push(format!("wave {wave} has {count} Tasks, Paralelo allows {allowed}"));
            }
        }
    }
    problems
}

/// `str.isdigit()` nos algarismos decimais, que são os que a coluna Wave usa.
fn is_digit(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| hangar_core::orq_codec::conductor::decimal(c).is_some())
}

pub(crate) struct Stamped {
    pub(crate) text: String,
    pub(crate) line: String,
}

/// O plano com a linha `Preparado:` nova logo depois do título; a antiga sai, nunca duplica.
pub(crate) fn stamp(text: &str, pj: &Project, date: &str) -> Stamped {
    let prova = match &pj.prova {
        Some((kind, n)) if kind == "lote" => format!("lote({n})"),
        Some((kind, _)) => kind.clone(),
        None => "None".to_owned(),
    };
    let par = match &pj.paralelo {
        Some(n) if *n == 1 => "sequencial".to_owned(),
        Some(n) => n.to_string(),
        None => "None".to_owned(),
    };
    let body = PREPARADO.replace_all(text, "");
    let body = BLANK_RUN.replace_all(&body, "\n\n").into_owned();
    let line = format!(
        "Preparado: {date} · paralelo {par} · prova {prova} · plan-check limpo · sha {}\n",
        crate::plan::sha(&body)
    );
    let mut lines = read::lines_with_ends(&body);
    lines.insert(1.min(lines.len()), &line);
    Stamped { text: lines.concat(), line }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJETO: &str = "# Plano\n\n## Projeto\nChecagens: `cargo check` `true`\nIntegração: —\nProva: lote(2)\nParalelo: até 3\nRevisão: sessão\nCorreção pelo revisor: até 20 linhas\n";

    #[test]
    fn project_reads_every_line_of_the_section() {
        let pj = project(PROJETO);
        assert_eq!(pj.checagens, Some(vec!["cargo check".to_owned(), "true".to_owned()]));
        assert_eq!(pj.integracao, Some(Vec::new()));
        assert_eq!(pj.prova, Some(("lote".to_owned(), Integer(2.into()))));
        assert_eq!(pj.paralelo, Some(Integer(3.into())));
        assert_eq!(pj.correcao, Some(Integer(20.into())));
        assert_eq!(pj.revisao.as_deref(), Some("sessao"));
    }

    #[test]
    fn project_marks_unreadable_lines_and_leaves_missing_ones_out() {
        let pj = project("## Projeto\nProva: às vezes\nParalelo: muito\nRevisão: talvez\nCorreção pelo revisor: nada\n");
        assert_eq!(pj.checagens, None);
        assert_eq!(pj.prova, Some(("?".to_owned(), zero())));
        assert_eq!(pj.paralelo, Some(zero()));
        assert_eq!(pj.revisao.as_deref(), Some("?"));
        assert_eq!(pj.correcao, Some(zero()));
        assert_eq!(project("## Projeto\nParalelo: sequencial\n").paralelo, Some(Integer(1.into())));
    }

    #[test]
    fn stamp_replaces_the_old_line_and_hashes_the_body() {
        let pj = project(PROJETO);
        let first = stamp(PROJETO, &pj, "2026-12-01");
        assert!(first.text.starts_with("# Plano\nPreparado: 2026-12-01 · paralelo 3 · prova lote(2) · plan-check limpo · sha "));
        let again = stamp(&first.text, &pj, "2026-12-02");
        assert_eq!(again.text.matches("Preparado: ").count(), 1);
        let sha = PREPARADO.captures(&again.text).unwrap()[1].to_owned();
        assert_eq!(sha, crate::plan::sha(&again.text));
    }

    #[test]
    fn structure_problems_name_each_gap() {
        let dir = tempfile::tempdir().unwrap();
        let text = "# P\n\n## Projeto\nChecagens: npm test\nIntegração: —\nProva: nenhuma\nRevisão: sessão\nCorreção pelo revisor: até 0 linhas\n\n## Tasks\n| # | What it is | Files | Verification | Wave | Roteiro |\n|---|---|---|---|---|---|\n| 1 | a | `sem/pasta/a.txt` |  | x | `r.md` |\n";
        let problems = structure_problems(text, &dir.path().join("p.md"), dir.path());
        assert_eq!(
            problems,
            [
                "## Projeto: missing line 'Paralelo:'",
                "## Projeto: Checagens has no `command`",
                "T1: neither the file nor its directory exists: sem/pasta/a.txt",
                "T1: no Verification",
                "T1: Wave is not a number: x",
                "T1: roteiro given but Prova: nenhuma",
            ]
        );
    }
}
