//! `orq lock`/`screen`: trava de recurso compartilhado por arquivo criado com exclusividade.
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use hangar_core::pycompat::py;

use super::args::Parsed;
use super::{Failure, Report, run};

/// Sessão que morreu segurando o recurso não congela o time.
const LOCK_STALE_S: f64 = 60. * 60.;

pub(crate) fn lock(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let action = parsed.choice(0, "action", &["take", "release"])?;
    let resource = if parsed.positionals().len() > 1 { parsed.positional(1) } else { "screen" };
    let owner = parsed.required("owner")?;
    let wait_min = parsed.float("wait-min")?.unwrap_or(20.);
    let d = run::base_dir(dir)?;
    let path = lock_path(&d, resource)?;
    match action {
        "release" => release(&d, &path, resource, owner),
        _ => take(&d, &path, resource, owner, wait_min),
    }
}

fn lock_path(d: &Path, resource: &str) -> Result<PathBuf, Failure> {
    let valid = !resource.is_empty()
        && resource.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !valid {
        return Err(Failure::Orq(format!(
            "resource name must be letters, digits, '.', '_' or '-': {}",
            py::py_repr(&Value::String(resource.to_owned()))
        )));
    }
    Ok(d.join(if resource == "screen" { "screen.lock".to_owned() } else { format!("lock-{resource}.lock") }))
}

fn release(d: &Path, path: &Path, resource: &str, owner: &str) -> Result<Report, Failure> {
    let held = holder(path)?;
    if held.as_deref() != Some(owner) {
        let who = held.filter(|h| !h.is_empty()).unwrap_or_else(|| "nobody".into());
        return Ok(Report::line(format!("not yours: held by {who}")).with_code(1));
    }
    fs::remove_file(path)?;
    run::journal_append(d, &format!("{resource} released by {owner}"))?;
    Ok(Report::line("released"))
}

fn take(d: &Path, path: &Path, resource: &str, owner: &str, wait_min: f64) -> Result<Report, Failure> {
    let deadline = run::epoch() + wait_min * 60.;
    loop {
        let created = create_new(path);
        let mut file = match created {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let held = holder(path)?;
                let modified = match fs::metadata(path).and_then(|m| m.modified()) {
                    Ok(modified) => modified,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                let age = seconds(SystemTime::now()) - seconds(modified);
                let minutes = (age / 60.).floor() as i64;
                if held.as_deref() == Some(owner) {
                    // Com escrita: no Windows, handle só de leitura não muda a data.
                    fs::OpenOptions::new().write(true).open(path)?.set_modified(SystemTime::now())?;
                    return Ok(Report::line("already yours (renewed)"));
                }
                let held = held.unwrap_or_else(|| "None".into());
                if age > LOCK_STALE_S {
                    match fs::remove_file(path) {
                        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                        _ => {}
                    }
                    run::journal_append(
                        d,
                        &format!("{resource} lock of {held} stale ({minutes} min), taken by {owner}"),
                    )?;
                    continue;
                }
                if run::epoch() >= deadline {
                    return Ok(Report::line(format!("held by {held} for {minutes} min")).with_code(1));
                }
                let pause = (deadline - run::epoch()).max(0.1).min(5.);
                std::thread::sleep(Duration::from_secs_f64(pause));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        file.write_all(owner.as_bytes())?;
        drop(file);
        run::journal_append(d, &format!("{resource} taken by {owner}"))?;
        return Ok(Report::line("taken"));
    }
}

/// `O_CREAT | O_EXCL | O_WRONLY`, modo 0644: quem cria é o dono.
fn create_new(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    options.open(path)
}

/// O dono gravado, sem espaços nas pontas; trava ausente é `None`.
fn holder(path: &Path) -> Result<Option<String>, Failure> {
    match fs::read(path) {
        Ok(raw) => {
            let text = String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?;
            Ok(Some(py::strip(&text).to_owned()))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn seconds(at: SystemTime) -> f64 {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => after.as_secs_f64(),
        Err(before) => -before.duration().as_secs_f64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::{Opt, parse};

    const OPTIONS: &[Opt] = &[Opt::Value("owner"), Opt::Value("wait-min")];

    fn call(dir: &Path, args: &[&str]) -> Report {
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let parsed = parse(&args, OPTIONS, Some(&["action", "resource"])).unwrap().unwrap();
        lock(dir.to_str(), &parsed).unwrap()
    }

    #[test]
    fn take_renew_refuse_and_release() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        assert_eq!(call(d, &["take", "db", "--owner", "ana"]).out, "taken\n");
        assert_eq!(fs::read_to_string(d.join("lock-db.lock")).unwrap(), "ana");
        assert_eq!(call(d, &["take", "db", "--owner", "ana"]).out, "already yours (renewed)\n");
        let refused = call(d, &["take", "db", "--owner", "bia", "--wait-min", "0"]);
        assert_eq!((refused.out.as_str(), refused.code), ("held by ana for 0 min\n", 1));
        let other = call(d, &["release", "db", "--owner", "bia"]);
        assert_eq!((other.out.as_str(), other.code), ("not yours: held by ana\n", 1));
        assert_eq!(call(d, &["release", "db", "--owner", "ana"]).out, "released\n");
        let journal = fs::read_to_string(d.join("registro.md")).unwrap();
        assert!(journal.contains(" · db taken by ana\n") && journal.contains(" · db released by ana\n"));
    }

    #[test]
    fn a_stale_lock_is_taken_over_and_journaled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("screen.lock");
        fs::write(&path, "velho\n").unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        let args: Vec<String> = ["take", "--owner", "novo"].iter().map(|s| (*s).to_owned()).collect();
        let parsed = parse(&args, OPTIONS, Some(&["action"])).unwrap().unwrap();
        assert_eq!(lock(dir.path().to_str(), &parsed).unwrap().out, "taken\n");
        let journal = fs::read_to_string(dir.path().join("registro.md")).unwrap();
        assert!(journal.contains(" · screen lock of velho stale (") && journal.contains(" min), taken by novo\n"), "{journal}");
    }

    #[test]
    fn a_resource_name_outside_the_alphabet_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(lock_path(dir.path(), "a/b"), Err(Failure::Orq(m)) if m.ends_with(": 'a/b'")));
    }
}
