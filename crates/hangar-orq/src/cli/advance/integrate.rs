//! A integração do que fechou: merge do commit conferido, a `Integração:` do plano e, vermelha, a
//! Task de volta ao executor.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::py;

use super::{StepError, merge, notice_once, say, wake};
use crate::cli::rounds::{field, same};
use crate::cli::{Failure, check, event, follow, jev, process, project, run};

/// O merge e o commit da união não passam disto; no fim, o grupo inteiro do git morre.
const MERGE_TIMEOUT: Duration = Duration::from_secs(900);
/// Abaixo disto decide a regra; ainda sem calibrar, como os limites da triagem estiveram.
const JEV_PICK_P: f64 = 0.85;

/// O código monta as opções e o Jev escolhe uma.
static RED: LazyLock<Value> = LazyLock::new(|| {
    json!({"type": "choice", "instructions": "A software team merged a finished Task into its main line and ran the integration commands. They failed; the failing command and the end of its output follow. What should happen?",
        "criteria": {
            "back": "the failure comes from the merged change: the Task goes back to its executor to fix",
            "retry": "the failure is transient and unrelated to the change (network, timeout, a busy port or device): run the same commands once more",
            "wake": "it needs a person: the environment is broken, or it is unclear whose failure it is",
            "none": "none of these"
        }})
});

/// Toda Task fechada e ainda não integrada, na ordem do fechamento. `false`: a linha principal
/// espera (vermelha, ou passo que falhou) e nada mais anda.
pub(super) fn integrate_all(d: &Path, cfg: &Value, acts: &mut Vec<String>) -> Result<bool, Failure> {
    let evs = run::events(d)?;
    for (n, close) in crate::state::closes(d).map_err(Failure::Orq)? {
        match crate::state::outcome(&evs, n.clone(), &close).as_deref() {
            Some("integrada" | "conflito") => continue,
            Some(_) => return Ok(false),
            None => {}
        }
        match integrate(d, cfg, &n, &py::py_str(&close["hash"]), acts) {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(error) => {
                acts.push(super::fail(d, "integrate", &json!(n), error.message())?);
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Merge quando o commit ainda não está na linha principal (Task de worktree), depois a
/// `Integração:`. `true`: verde, ou conflito que deixou a linha principal intacta; `false`: a
/// linha principal espera alguém.
fn integrate(d: &Path, cfg: &Value, n: &Integer, hash: &str, acts: &mut Vec<String>) -> Result<bool, StepError> {
    let repo = py::py_str(&cfg["repo"]);
    let task = json!(n);
    // O git faz merge sobre mudança não commitada que ele não toca, e a `Integração:` a testaria junto.
    if !py::strip(&process::git(&repo, &["status", "--porcelain", "--untracked-files=no"])?).is_empty() {
        let text = format!("T{n}: a linha principal tem mudanças não commitadas; a integração espera a árvore limpa");
        notice_once(d, &text, &task)?;
        return Ok(false);
    }
    let needs_merge = !process::git_succeeds(&repo, &["merge-base", "--is-ancestor", hash, "HEAD"])?;
    let beat = d.join("advance.lock");
    if needs_merge {
        check::touch(&beat);
        if let Some((files, why)) = merge::merge(d, &repo, n, hash, MERGE_TIMEOUT)? {
            conflict(d, n, &files, &why, acts)?;
            return Ok(true);
        }
    }
    let head = py::strip(&process::git(&repo, &["rev-parse", "HEAD"])?).to_owned();
    let short = super::head(&head, 12);
    let commands = project::plan_of(d)?.integration.unwrap_or_default();
    let mut log = d.join("checks").join(format!("integration-t{n}-{short}.log"));
    let (mut ok, mut why) = check::run_checks_beating(Path::new(&repo), &commands, &log, Some(beat.as_path()))?;
    let mut choice = "back";
    if !ok {
        choice = red_choice(d, cfg, n, &why, &log);
        if choice == "retry" {
            follow::timeline(d, "advance", &format!("T{n}: integração vermelha, rodando de novo uma vez"), &task);
            log = retry_log(&log);
            (ok, why) = check::run_checks_beating(Path::new(&repo), &commands, &log, Some(beat.as_path()))?;
            // O segundo vermelho nunca roda de novo.
            choice = "back";
        }
    }
    if ok {
        event::append(d, json!({"tipo": "integrada", "task": n, "commit": head}))?;
        let (merged, through) = if needs_merge { (" (merge)", "merge → ") } else { ("", "") };
        run::journal_append(d, &format!("integrated T{n} at {short}{merged}"))?;
        follow::timeline(d, "advance", &format!("T{n} fechada → {through}integração verde"), &task);
        acts.push(format!("integrated T{n} {short}"));
        return Ok(true);
    }
    event::append(d, json!({"tipo": "integracao_vermelha", "task": n, "motivo": log.to_string_lossy()}))?;
    run::journal_append(d, &format!("integration red after T{n}: {why}"))?;
    if choice == "wake" {
        wake(
            d,
            &format!("[decisao] Integration red after T{n}: {why}. The main line keeps the merge; decide: back to its executor, run again, or something else."),
            &format!("acordou o árbitro: integração vermelha depois da T{n} (o Jev pediu)"),
            &task,
            "woke",
        )?;
        acts.push(format!("red T{n}: arbiter woken"));
    } else {
        back_to_executor(d, &repo, n, &why, &log)?;
        acts.push(format!("red T{n}: back to its executor"));
    }
    Ok(false)
}

/// Conflito que não é aditivo: o merge já foi desfeito; o árbitro acorda uma vez por Task.
fn conflict(d: &Path, n: &Integer, files: &[String], why: &str, acts: &mut Vec<String>) -> Result<(), StepError> {
    let (en, pt) = match collided_with(d, files, n)? {
        Some(other) => {
            let other = format!("T{}", py::py_str(&other));
            (other.clone(), other)
        }
        None => ("the main line".to_owned(), "a linha principal".to_owned()),
    };
    let names = files.join(", ");
    let reason = if why.is_empty() { String::new() } else { format!(" ({why})") };
    event::append(d, json!({"tipo": "conflito", "task": n, "motivo": format!("{names} with {en}{reason}")}))?;
    acts.push(format!("conflict T{n}: {names}"));
    let woke = wake(
        d,
        &format!("[decisao] T{n} conflicted with {en} in {names}{reason}. Merge aborted: the main line is as before."),
        &format!("acordou o árbitro: T{n} conflitou com {pt} em {names}"),
        &json!(n),
        "woke",
    );
    if let Err(error) = woke {
        run::journal_append(d, &format!("advance: arbiter not woken about the T{n} conflict: {}", error.message()))?;
    }
    Ok(())
}

/// A última Task integrada cujos `Files` do plano cobrem um arquivo em conflito.
fn collided_with(d: &Path, files: &[String], n: &Integer) -> Result<Option<Value>, Failure> {
    let cfg = run::config(d)?;
    let tasks = match cfg.get("plan").filter(|plan| crate::truthy(plan)) {
        Some(plan) => crate::plan::tasks(&project::plan_text(&py::py_str(plan))?),
        None => Vec::new(),
    };
    let me = json!(n);
    for ev in run::events(d)?.iter().rev() {
        let task = field(ev, "task");
        if crate::kind(ev) != "integrada" || same(task, &me) {
            continue;
        }
        let owned = tasks.iter().rev().find(|t| same(&t["n"], task)).map_or(&[][..], |t| crate::array(&t["files"]));
        let covers = owned.iter().map(crate::text).any(|owned| {
            let dir = format!("{}/", owned.trim_end_matches('/'));
            files.iter().any(|f| f == owned || f.starts_with(&dir))
        });
        if covers {
            return Ok(Some(task.clone()));
        }
    }
    Ok(None)
}

/// Sem chave, com erro, dúvida ou no modo sombra vale a regra: volta à Task, nunca roda de novo.
fn red_choice(d: &Path, cfg: &Value, n: &Integer, why: &str, log: &Path) -> &'static str {
    let config = jev::config(true);
    if config.key.is_empty() {
        return "back";
    }
    let tail = fs::read(log).map(|raw| last_chars(&String::from_utf8_lossy(&raw), 8000)).unwrap_or_default();
    let pick = match jev::pick(&config, &format!("{why}\n\n{tail}"), "red", &RED, JEV_PICK_P).as_deref() {
        Some("retry") => Some("retry"),
        Some("wake") => Some("wake"),
        Some("back") => Some("back"),
        _ => None,
    };
    if cfg["jev"] == "on" {
        return pick.unwrap_or("back");
    }
    if let Some(pick) = pick {
        let said = match pick {
            "retry" => "rodar de novo",
            "wake" => "acordar o árbitro",
            _ => "devolver à Task",
        };
        let text = format!("T{n}: o Jev escolheria \"{said}\"; só anotando, a regra devolve à Task");
        follow::timeline(d, "notice", &text, &json!(n));
    }
    "back"
}

/// A regra da página para a integração vermelha: a Task volta ao executor, que conserta na linha
/// principal; o revisor julga antes do commit novo.
fn back_to_executor(d: &Path, repo: &str, n: &Integer, why: &str, log: &Path) -> Result<(), StepError> {
    let me = json!(n);
    let started = run::events(d)?.into_iter().rev().find(|e| crate::kind(e) == "task_inicio" && same(field(e, "task"), &me));
    // Os papéis depois das trocas.
    let roles = run::state(d)?["roles"].get(n.to_string()).cloned().unwrap_or(Value::Null);
    let executor = roles.get("executor").filter(|e| crate::truthy(e)).cloned();
    let (Some(started), Some(executor)) = (started, executor) else {
        return Err(Failure::Orq(format!("Task {n} has no task_inicio: executor unknown")).into());
    };
    wait_past_close(d, n)?;
    let title = Some(field(&started, "titulo")).filter(|t| crate::truthy(t)).cloned().unwrap_or_else(|| json!(format!("Task {n}")));
    let par = roles.get("par").cloned().unwrap_or(Value::Null);
    let ev = event::append(d, json!({"tipo": "task_inicio", "task": n, "titulo": title, "executor": executor, "par": par}))?;
    run::journal_append(d, &event::line(&ev))?;
    let executor = py::py_str(&executor);
    say(
        d,
        &executor,
        &format!(
            "[decisao] Integration red after Task {n} was merged: {why} (log {}). Fix it on the main line, {repo}, not in a worktree: freeze the round and deliver it to your reviewer as usual; the commit closes with `orq commit --task {n} --hash <hash>`, without --repo.",
            log.display()
        ),
    )?;
    follow::timeline(d, "advance", &format!("T{n}: integração vermelha → devolvida ao executor {executor}"), &me);
    Ok(())
}

/// Um `task_inicio` no mesmo segundo do fechamento não reabriria a Task (precisão de segundos).
fn wait_past_close(d: &Path, n: &Integer) -> Result<(), Failure> {
    let closes = crate::state::closes(d).map_err(Failure::Orq)?;
    let Some(closed_at) = closes.get(n).map(|c| &c["ts"]).filter(|ts| crate::truthy(ts)).map(py::py_str) else {
        return Ok(());
    };
    let deadline = Instant::now() + Duration::from_millis(1500);
    while run::now() <= closed_at && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// `integration-t1-abc.log` → `integration-t1-abc-retry.log`.
fn retry_log(log: &Path) -> PathBuf {
    let stem = log.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    log.with_file_name(format!("{stem}-retry.log"))
}

/// `texto[-n:]` do Python.
fn last_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}
