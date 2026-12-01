//! `orq review-package`: tudo o que o revisor subagente vê, montado pelo orq; o executor não escolhe.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::py;

use super::args::Parsed;
use super::rounds::{field, same};
use super::{Failure, Report, follow, process, project, read, rounds, run};

pub(crate) fn review_package(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    parsed.require(&["task", "rodada"])?;
    let task = parsed.int("task")?.ok_or_else(|| Failure::Usage("argument --task: expected one argument".into()))?;
    let round = parsed.int("rodada")?.ok_or_else(|| Failure::Usage("argument --rodada: expected one argument".into()))?;
    let d = run::base_dir(dir)?;
    let config = run::config(&d)?;
    let repo = run::repo(parsed, &config)?;
    // Sem o roteador o pacote mandaria o revisor a um comando que não existe.
    let router = follow::router().map_err(|e| Failure::Orq(e.to_string()))?;
    let out = write(&d, &config, &repo, &task, &round, parsed.value("report"), &router)?;
    Ok(Report::line(out.display().to_string()))
}

/// Grava `review/task<N>-r<R>.md` e devolve o caminho; `router` é o comando do veredito.
pub(crate) fn write(
    d: &Path,
    config: &Value,
    repo: &str,
    task: &Integer,
    round: &Integer,
    report: Option<&str>,
    router: &Path,
) -> Result<PathBuf, Failure> {
    let (task_value, round_value) = (json!(task), json!(round));
    let object = rounds::round_object(d, &task_value, &round_value)?
        .filter(|o| !o.is_empty())
        .ok_or_else(|| Failure::Orq(format!("round {round} of Task {task} was never delivered")))?;
    let (common, own) = contract(config, task)?;
    let plan = config.get("plan").filter(|p| crate::truthy(p)).map(py::py_str);
    let ptext = match &plan {
        Some(plan) => project::plan_text(plan)?,
        None => String::new(),
    };
    let wanted = task.to_string();
    let row = crate::plan::tasks(&ptext).into_iter().find(|t| same(&t["n"], &task_value));
    // A linha crua guarda "What it is" e "Where in their plan": o requisito que o revisor julga.
    let table: Vec<String> =
        crate::plan::section(&ptext, "Tasks").into_iter().filter(|l| py::strip(l).starts_with('|')).collect();
    let raw = table.iter().skip(2).find(|l| {
        let cells = py::strip(l).trim_matches('|');
        py::strip(cells.split('|').next().unwrap_or("")) == wanted
    });
    let users_plan = py::splitlines(&ptext).into_iter().find(|l| l.starts_with("User's plan:")).unwrap_or("");
    let plan_row = match raw {
        Some(raw) => {
            let parts = [users_plan].into_iter().chain(table.iter().take(2).map(String::as_str)).chain([raw.as_str()]);
            parts.filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n")
        }
        None => "(no plan row)".to_owned(),
    };
    let short: String = object.chars().take(12).collect();
    let check = run::jsonl(&d.join("checks.jsonl"))?.into_iter().rev().find(|c| {
        same(field(c, "task"), &task_value) && field(c, "commit").as_str().is_some_and(|commit| commit.starts_with(&short))
    });
    let check_log = check.map(|c| field(&c, "log").clone()).filter(crate::truthy).map_or_else(|| "none".to_owned(), |l| py::py_str(&l));
    let events = run::events(d)?;
    let delivered = events.iter().rev().find(|e| {
        crate::kind(e) == "entrega" && same(field(e, "task"), &task_value) && same(field(e, "rodada"), &round_value)
    });
    let truthy_text = |value: &Value| crate::truthy(value).then(|| py::py_str(value));
    let patch_of = delivered.and_then(|e| truthy_text(field(e, "motivo"))).unwrap_or_default();
    let phase = delivered.and_then(|e| truthy_text(field(e, "fase")));
    // O revisor novo da rodada do patch confere estes bloqueios; causa repetida pede --reincide.
    let earlier: Vec<String> = events
        .iter()
        .filter(|e| crate::kind(e) == "veredito" && same(field(e, "task"), &task_value))
        .filter(|e| crate::integer(field(e, "rodada")).is_some_and(|r| r.0 < round.0))
        .map(|e| {
            let mut line = format!(
                "- round {}: {}, report {}",
                py::py_str(field(e, "rodada")),
                py::py_str(field(e, "resultado")),
                truthy_text(field(e, "motivo")).unwrap_or_else(|| "none".to_owned())
            );
            if let Some(patch) = truthy_text(field(e, "patch")) {
                line.push_str(&format!(", patch {patch}"));
            }
            line
        })
        .collect();
    // Relativo ao plano no plano; o revisor roda em outra pasta e precisa de um caminho que abra.
    let roteiro = row.as_ref().map(|r| crate::text(&r["roteiro"])).filter(|r| !r.is_empty()).map(|r| {
        let plan = run::resolve(&run::expand_user(plan.as_deref().unwrap_or_default()));
        run::normalize(&plan.parent().unwrap_or(&plan).join(r)).display().to_string()
    });
    let report = match report {
        Some(path) => text_file(Path::new(path))?,
        None => "(no report given)".to_owned(),
    };
    let base = format!("{object}^1");
    let diff = format!(
        "{}\n{}",
        universal(&process::git(repo, &["diff", "--stat", &base, &object])?),
        universal(&process::git(repo, &["diff", &base, &object])?)
    );
    let out = d.join("review").join(format!("task{task}-r{round}.md"));
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let dir = d.display();
    let mut verdict = format!(
        "{} --dir {dir} event veredito --task {task} --rodada {round} --resultado <aprova|reprova|devolvido|corrige> --sessao revisor-orq --motivo {dir}/pareceres/task{task}-r{round}.md --repo {repo}",
        router.display()
    );
    if let Some(phase) = &phase {
        verdict.push_str(&format!(" --fase {phase}"));
    }
    let lines = [
        format!("# Review package — Task {task}, round {round}"),
        format!("Object: {object}  Base: {base}  Repo: {repo}  Durable dir: {dir}"),
        format!("Phase: {}", phase.as_deref().unwrap_or("none")),
        if patch_of.contains("reviewer patch") { format!("This round is {patch_of}.") } else { String::new() },
        "## Contract".into(),
        run::rstrip(&common).to_owned(),
        run::rstrip(&own).to_owned(),
        "## Plan row".into(),
        plan_row,
        "## Roteiro".into(),
        roteiro.unwrap_or_else(|| "none".into()),
        "## Check log".into(),
        check_log,
        "## Earlier verdicts".into(),
        if earlier.is_empty() { "none".into() } else { earlier.join("\n") },
        "## Round report".into(),
        run::rstrip(&report).to_owned(),
        "## Diff".into(),
        "```diff".into(),
        run::rstrip(&diff).to_owned(),
        "```".into(),
        "## How to answer".into(),
        format!(
            "Write the report to {dir}/pareceres/task{task}-r{round}.md (and the patch, for corrige, to {dir}/pareceres/task{task}-r{round}.patch, passing --patch). Then run:\n{verdict}"
        ),
    ];
    fs::write(&out, format!("{}\n", lines.join("\n")))?;
    Ok(out)
}

/// A parte comum do contrato e a seção desta Task; contrato ausente não impede o pacote.
fn contract(config: &Value, task: &Integer) -> Result<(String, String), Failure> {
    let path = config
        .get("contract")
        .map(py::py_str)
        .ok_or_else(|| Failure::Unexpected("orq.json sem contract".into()))?;
    let text = match fs::read(&path) {
        Ok(raw) => universal(&String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(("(no contract)".into(), format!("(no '## Task {task}' section)")));
        }
        Err(error) => return Err(error.into()),
    };
    let (common, sections) = read::contract_parts(&text);
    let own = sections
        .into_iter()
        .find(|(n, _)| n == task)
        .map_or_else(|| format!("(no '## Task {task}' section)"), |(_, own)| own);
    Ok((common, own))
}

/// `Path.read_text()`: UTF-8 estrito e quebras universais.
fn text_file(path: &Path) -> Result<String, Failure> {
    let raw = fs::read(path)?;
    Ok(universal(&String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?))
}

/// As quebras universais do modo texto do Python, também na saída do git.
fn universal(text: &str) -> String {
    if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text.to_owned() }
}
