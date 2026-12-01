//! `orq check`: as checagens do plano numa rodada congelada, e o registro que a entrega confere.
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};

use hangar_core::orq_codec::codec;
use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::{py, pyjson};

use super::args::Parsed;
use super::process::{self, Ended};
use super::{Failure, Report, project, run};

/// Prazo de cada checagem; no fim dele o grupo inteiro do comando morre.
const CHECK_TIMEOUT: Duration = Duration::from_secs(900);

/// Cada comando no repositório, saída no `log`; para na primeira falha e devolve a frase dela.
pub(crate) fn run_checks(repo: &Path, commands: &[String], log: &Path) -> io::Result<(bool, String)> {
    run_checks_beating(repo, commands, log, None)
}

/// `run_checks` que toca `beat` antes de cada comando: a idade dele separa a passada lenta da presa.
pub(crate) fn run_checks_beating(
    repo: &Path,
    commands: &[String],
    log: &Path,
    beat: Option<&Path>,
) -> io::Result<(bool, String)> {
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(log)?;
    for line in commands {
        if let Some(beat) = beat {
            touch(beat);
        }
        file.write_all(format!("$ {line}\n").as_bytes())?;
        file.flush()?;
        let mut command = process::shell(line, repo);
        // Sem terminal: o grupo próprio leria o tty e pararia em SIGTTIN.
        command.stdin(Stdio::null()).stdout(file.try_clone()?).stderr(file.try_clone()?);
        let code = match process::run_bounded(&mut command, CHECK_TIMEOUT)? {
            Ended::Exited(status) => process::return_code(status).to_string(),
            Ended::TimedOut => "timeout".to_owned(),
        };
        if code != "0" {
            return Ok((false, format!("check failed: `{line}` (rc={code}), log {}", log.display())));
        }
    }
    Ok((true, String::new()))
}

/// Batimento, não passo: arquivo que não se toca faz o vigia, no pior caso, alarmar tarde.
pub(crate) fn touch(path: &Path) {
    let _ = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(std::time::SystemTime::now()));
}

pub(crate) fn record_check(d: &Path, task: &Integer, commit: &str, ok: bool, log: &str) -> io::Result<()> {
    let row = json!({"ts": run::now(), "task": task, "commit": commit, "ok": ok, "log": log});
    run::append_line(&d.join("checks.jsonl"), &pyjson::dumps(&row, false))
}

/// A última checagem desta Task neste objeto passou. Prefixo vazio casaria qualquer objeto da Task.
pub(crate) fn check_ok(d: &Path, task: &Value, commit: &str) -> Result<bool, Failure> {
    if commit.is_empty() {
        return Ok(false);
    }
    let text = match fs::read(d.join("checks.jsonl")) {
        Ok(raw) => String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let mut last: Option<Value> = None;
    for line in py::splitlines(&text) {
        let Some(row) = codec::loads(py::strip(line)).filter(Value::is_object) else { continue };
        let got = row.get("commit").and_then(Value::as_str).unwrap_or("");
        if super::rounds::same(row.get("task").unwrap_or(&Value::Null), task)
            && !got.is_empty()
            && (got.starts_with(commit) || commit.starts_with(got))
        {
            last = Some(row);
        }
    }
    Ok(last.is_some_and(|row| crate::truthy(&row["ok"])))
}

pub(crate) fn check(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    parsed.require(&["task", "commit"])?;
    let task = parsed.int("task")?.ok_or_else(|| Failure::Usage("argument --task: expected one argument".into()))?;
    let commit = parsed.required("commit")?;
    let d = run::base_dir(dir)?;
    let config = run::config(&d)?;
    let repo = run::repo(parsed, &config)?;
    let full = py::strip(&process::git(&repo, &["rev-parse", "--verify", &format!("{commit}^{{commit}}")])?).to_owned();
    let short: String = full.chars().take(12).collect();
    // As checagens julgam a rodada congelada: árvore que andou faria o log mentir.
    if !process::git_succeeds(&repo, &["diff", "--quiet", &full, "--"])? {
        return Err(Failure::Orq(format!("worktree differs from {short}: freeze the round first, then check")));
    }
    let commands = project::plan_of(&d)?.checagens.unwrap_or_default();
    let log = d.join("checks").join(format!("task{task}-{short}.log"));
    if commands.is_empty() {
        record_check(&d, &task, &full, true, "")?;
        return Ok(Report::line(format!("check T{task}: nothing declared")));
    }
    let (ok, why) = run_checks(Path::new(&repo), &commands, &log)?;
    record_check(&d, &task, &full, ok, &log.to_string_lossy())?;
    run::journal_append(&d, &format!("check T{task} {short}: {}", if ok { "ok" } else { why.as_str() }))?;
    if ok {
        let n = commands.len();
        Ok(Report::line(format!("check T{task} ok {n}/{n}, log {}", log.display())))
    } else {
        Ok(Report::line(why).with_code(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_ok_takes_the_last_row_of_the_task_by_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let rows = [
            json!({"ts": "x", "task": 1, "commit": "abcdef0123", "ok": true, "log": ""}),
            json!({"ts": "x", "task": 2, "commit": "abcdef0123", "ok": false, "log": ""}),
            json!({"ts": "x", "task": 1, "commit": "ffff", "ok": false, "log": ""}),
        ];
        let text: String = rows.iter().map(|r| format!("{}\n", pyjson::dumps(r, false))).collect();
        fs::write(dir.path().join("checks.jsonl"), format!("não é json\n{text}")).unwrap();
        let one = json!(1);
        assert!(check_ok(dir.path(), &one, "abcdef").unwrap());
        assert!(check_ok(dir.path(), &one, "abcdef0123456").unwrap());
        assert!(!check_ok(dir.path(), &one, "ffff").unwrap());
        assert!(!check_ok(dir.path(), &json!(2), "abcdef").unwrap());
        assert!(!check_ok(dir.path(), &one, "").unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn run_checks_stops_at_the_first_failure_with_its_return_code() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("logs").join("c.log");
        let commands = ["echo um".to_owned(), "echo dois; exit 4".to_owned(), "echo nunca".to_owned()];
        let (ok, why) = run_checks(dir.path(), &commands, &log).unwrap();
        assert!(!ok);
        assert_eq!(why, format!("check failed: `echo dois; exit 4` (rc=4), log {}", log.display()));
        assert_eq!(fs::read_to_string(&log).unwrap(), "$ echo um\num\n$ echo dois; exit 4\ndois\n");
    }
}
