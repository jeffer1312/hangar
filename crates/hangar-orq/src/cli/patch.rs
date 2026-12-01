//! `orq apply-patch`: a rodada R mais o patch do revisor vira a rodada R+1, congelada, checada e
//! devolvida ao revisor.
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::json;

use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::py;

use super::args::Parsed;
use super::rounds::{field, same};
use super::roster::{SUBAGENT, role};
use super::{Failure, Report, check, event, follow, process, project, rounds, run};

pub(crate) fn apply_patch(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    parsed.require(&["task"])?;
    let task = parsed.int("task")?.ok_or_else(|| Failure::Usage("argument --task: expected one argument".into()))?;
    let d = run::base_dir(dir)?;
    let config = run::config(&d)?;
    let repo = run::repo(parsed, &config)?;
    let task_value = json!(task);
    let events = run::events(&d)?;
    let verdict = events
        .iter()
        .rev()
        .find(|e| crate::kind(e) == "veredito" && same(field(e, "task"), &task_value) && field(e, "resultado") == "corrige")
        .ok_or_else(|| Failure::Orq(format!("no corrige for Task {task}")))?;
    let round = crate::integer(field(verdict, "rodada"))
        .ok_or_else(|| Failure::Orq(format!("the corrige of Task {task} has no round number")))?;
    // O `orq event` já conferiu o patch; veredito sem ele não pode aplicar nada.
    let patch = field(verdict, "patch").as_str().filter(|p| !p.is_empty()).map(str::to_owned)
        .ok_or_else(|| Failure::Orq(format!("the corrige of Task {task} names no patch")))?;
    let next = Integer(round.0.clone() + num_bigint::BigInt::from(1));
    if rounds::round_object(&d, &task_value, &json!(next))?.is_some_and(|o| !o.is_empty()) {
        return Err(Failure::Orq(format!("round {next} of Task {task} already delivered")));
    }
    let object = rounds::round_object(&d, &task_value, &json!(round))?
        .filter(|o| !o.is_empty())
        .ok_or_else(|| Failure::Orq(format!("round {round} of Task {task} was never delivered")))?;
    if !process::git_succeeds(&repo, &["diff", "--quiet", &object, "--"])? {
        let short: String = object.chars().take(12).collect();
        return Err(Failure::Orq(format!(
            "worktree differs from round {round} ({short}): the patch was made for that round"
        )));
    }
    // Lido antes de aplicar: plano ilegível não deixa a árvore no meio do caminho.
    let commands = project::plan_of(&d)?.checagens.unwrap_or_default();
    let applied = git_apply(&repo, &["apply", "--index", &patch])?;
    if !applied.status.success() {
        return Ok(Report::line(format!(
            "patch does not apply: {}; the patch is your recipe now: fix it yourself and deliver round {next} as usual.",
            head(&applied.stderr)
        ))
        .with_code(1));
    }
    // Congelada antes das checagens: checagem que escreve arquivo não vaza para a rodada R+1.
    let frozen = py::strip(&process::git(&repo, &["stash", "create"])?).to_owned();
    process::git(&repo, &["stash", "store", "-m", &format!("task-{task} round {next} (reviewer patch)"), &frozen])?;
    let log = d.join("checks").join(format!("task{task}-r{next}-patch.log"));
    let (ok, why) = check::run_checks(Path::new(&repo), &commands, &log)?;
    if !ok {
        let undo = git_apply(&repo, &["apply", "-R", "--index", &patch])?;
        let text = if undo.status.success() {
            format!(
                "{why}. Worktree back to round {round}; the patch is your recipe now: fix it yourself and deliver round {next} as usual."
            )
        } else {
            format!("{why}. Worktree NOT restored to round {round}: {}", head(&undo.stderr))
        };
        return Ok(Report::line(text).with_code(1));
    }
    check::record_check(&d, &task, &frozen, true, &log.to_string_lossy())?;
    let mut ev = json!({
        "tipo": "entrega",
        "task": task,
        "rodada": next,
        "commit": frozen,
        "motivo": format!("round {round} + reviewer patch {patch}"),
    });
    // O patch mudou código: rodada de prova volta à revisão de código e a prova roda de novo.
    let delivered = events.iter().rev().find(|e| {
        crate::kind(e) == "entrega" && same(field(e, "task"), &task_value) && same(field(e, "rodada"), &json!(round))
    });
    if delivered.is_some_and(|e| crate::truthy(field(e, "fase"))) {
        ev["fase"] = json!("codigo");
    }
    let ev = event::append(&d, ev)?;
    run::journal_append(&d, &event::line(&ev))?;
    let st = run::state(&d)?;
    let reviewer = role(&st, &task_value, "par");
    if *reviewer == SUBAGENT {
        return Ok(Report::line(format!(
            "round {next} frozen: {frozen}. Now run `orq review-package --task {task} --rodada {next}` and dispatch a NEW revisor-orq with that path: it judges the patch fresh."
        )));
    }
    if !crate::truthy(reviewer) {
        return Err(Failure::Orq(format!("Task {task} has no task_inicio: reviewer unknown")));
    }
    follow::send(
        &py::py_str(reviewer),
        &format!(
            "Task {task} round {next} = round {round} + your patch {patch}, checks ok, object {frozen}. Review the patch with a clean-context subagent (revisor.md, \"Round of your own patch\") and give the verdict of round {next}."
        ),
        false,
        false,
    )?;
    Ok(Report::line(format!("round {next} frozen: {frozen}")))
}

/// `git -C <repo> apply …` com a saída de volta: a falha vira texto para a sessão, não erro do orq.
fn git_apply(repo: &str, args: &[&str]) -> Result<Output, Failure> {
    Ok(Command::new("git").args(["-C", repo]).args(args).stdin(Stdio::null()).output()?)
}

/// `stderr.strip()[:300]`.
fn head(stderr: &[u8]) -> String {
    py::strip(&String::from_utf8_lossy(stderr)).chars().take(300).collect()
}
