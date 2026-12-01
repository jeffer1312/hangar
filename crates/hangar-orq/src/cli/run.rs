//! A pasta durável da execução: `--dir`/`ORQ_DIR`, o `orq.json` e o registro (`registro.md`).
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use hangar_core::pycompat::py;

use super::Failure;
use super::args::Parsed;

/// Acima disso o registro vira `registro-arquivo-N.md` e recomeça.
const JOURNAL_CAP: u64 = 40_000;

/// `datetime.now().astimezone().isoformat(timespec="seconds")`.
pub(crate) fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// `time.time()`.
pub(crate) fn epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64())
}

pub(crate) fn base_dir(arg: Option<&str>) -> Result<PathBuf, Failure> {
    let raw = arg
        .filter(|raw| !raw.is_empty())
        .map(str::to_owned)
        .or_else(|| std::env::var("ORQ_DIR").ok().filter(|raw| !raw.is_empty()))
        .ok_or_else(|| Failure::Orq("no directory: pass --dir or set ORQ_DIR".into()))?;
    let dir = expand_user(&raw);
    if dir.is_dir() {
        Ok(dir)
    } else {
        Err(Failure::Orq(format!("directory does not exist: {}", dir.display())))
    }
}

/// `Path(raw).expanduser()`, com a normalização que o `Path` do Python faz ao exibir.
pub(crate) fn expand_user(raw: &str) -> PathBuf {
    let expanded = match raw.strip_prefix('~') {
        Some("") => crate::common::home(),
        Some(rest) if rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\')) => {
            crate::common::home().join(&rest[1..])
        }
        _ => PathBuf::from(raw),
    };
    normalize(&expanded)
}

/// Sem `.` no meio nem barra no fim, como o `str(Path)` do Python.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let kept: PathBuf = path.components().filter(|c| *c != Component::CurDir).collect();
    if kept.as_os_str().is_empty() { PathBuf::from(".") } else { kept }
}

/// `Path.resolve()` sem `strict`: resolve o que existe e acrescenta o resto.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(path) {
        // Sem o prefixo `\\?\` do Windows: o caminho vai impresso para a sessão.
        return hangar_core::fs::without_verbatim(real);
    }
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    match (absolute.parent(), absolute.file_name()) {
        (Some(parent), Some(name)) if parent != absolute => resolve(parent).join(name),
        _ => absolute,
    }
}

pub(crate) fn config(dir: &Path) -> Result<Value, Failure> {
    match crate::runs::optional_json(&dir.join("orq.json")) {
        Ok(Some(config)) => Ok(config),
        Ok(None) => Err(Failure::Orq(format!(
            "{}/orq.json missing: the arbiter runs `orq init` at launch",
            dir.display()
        ))),
        Err(error) => Err(Failure::Unexpected(error.to_string())),
    }
}

/// Uma linha por entrada, para `read journal` filtrar sem ler parágrafos.
pub(crate) fn journal_append(dir: &Path, text: &str) -> io::Result<()> {
    let journal = dir.join("registro.md");
    let body: Vec<&str> = py::splitlines(py::strip(text));
    let line = format!("- {} · {}\n", now(), body.join(" ⏎ "));
    let size = match fs::metadata(&journal) {
        Ok(meta) => Some(meta.len()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if size.is_some_and(|size| size + line.len() as u64 > JOURNAL_CAP) {
        let mut n = 1;
        while dir.join(format!("registro-arquivo-{n}.md")).exists() {
            n += 1;
        }
        fs::rename(&journal, dir.join(format!("registro-arquivo-{n}.md")))?;
        fs::write(
            &journal,
            format!("- {} · journal continues; older entries in registro-arquivo-{n}.md\n", now()),
        )?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&journal)?
        .write_all(line.as_bytes())
}

/// Uma linha no fim de um `.jsonl`, numa escrita só.
pub(crate) fn append_line(path: &Path, line: &str) -> io::Result<()> {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(format!("{line}\n").as_bytes())
}

/// `--repo` da Task, ou o do `orq.json`.
pub(crate) fn repo(parsed: &Parsed, config: &Value) -> Result<String, Failure> {
    match parsed.value("repo").filter(|repo| !repo.is_empty()) {
        Some(repo) => Ok(repo.to_owned()),
        None => config
            .get("repo")
            .map(py::py_str)
            .ok_or_else(|| Failure::Unexpected("orq.json sem repo".into())),
    }
}

/// O `eventos.jsonl` inteiro, como o leitor do servidor.
pub(crate) fn events(dir: &Path) -> Result<Vec<Value>, Failure> {
    crate::runs::lines(&dir.join("eventos.jsonl"), true).map_err(|e| Failure::Orq(e.to_string()))
}

/// O estado da execução que `ball` e o vigia leem.
pub(crate) fn state(dir: &Path) -> Result<Value, Failure> {
    crate::state::read(dir).map_err(Failure::Orq)
}

/// Guarda a cópia do plano no fluxo de escrita; consultar o histórico não grava nada. `path` ausente
/// é o plano do `orq.json`. Falha vai ao registro e nunca custa o passo.
pub(crate) fn snapshot_plan(dir: &Path, path: Option<&str>) {
    let saved = (|| -> Result<(), String> {
        let plan = match path {
            Some(plan) => plan.to_owned(),
            None => match crate::runs::optional_json(&dir.join("orq.json")).map_err(|e| e.to_string())? {
                None => return Ok(()),
                Some(Value::Object(config)) => config.get("plan").filter(|p| crate::truthy(p)).map(py::py_str).unwrap_or_default(),
                Some(_) => return Err("orq.json não é um objeto".into()),
            },
        };
        if plan.is_empty() {
            return Ok(());
        }
        let text = super::project::plan_text(&plan).map_err(|f| f.message().to_owned())?;
        hangar_core::fs::atomic_write(&dir.join("plan.snapshot.md"), text.as_bytes()).map_err(|e| e.to_string())
    })();
    if let Err(error) = saved {
        super::follow::journal_or_warn(dir, &format!("falha ao preservar plano: {error}"));
    }
}

/// `str.rstrip()` do Python.
pub(crate) fn rstrip(text: &str) -> &str {
    text.trim_end_matches(py::is_space)
}

/// As linhas-objeto de um `.jsonl`; arquivo ausente é lista vazia.
pub(crate) fn jsonl(path: &Path) -> io::Result<Vec<Value>> {
    crate::runs::lines(path, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_line_joins_the_lines_and_keeps_the_offset() {
        let dir = tempfile::tempdir().unwrap();
        journal_append(dir.path(), "  primeira\nsegunda  \n").unwrap();
        let text = fs::read_to_string(dir.path().join("registro.md")).unwrap();
        let re = regex::Regex::new(r"^- \d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d · primeira ⏎ segunda\n$").unwrap();
        assert!(re.is_match(&text), "{text:?}");
    }

    #[test]
    fn journal_over_the_cap_moves_to_the_next_free_archive() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("registro-arquivo-1.md"), "velho").unwrap();
        fs::write(dir.path().join("registro.md"), "x".repeat(39_990)).unwrap();
        journal_append(dir.path(), "nova").unwrap();
        assert_eq!(fs::read_to_string(dir.path().join("registro-arquivo-2.md")).unwrap().len(), 39_990);
        let text = fs::read_to_string(dir.path().join("registro.md")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].ends_with(" · journal continues; older entries in registro-arquivo-2.md"));
        assert!(lines[1].ends_with(" · nova"));
    }

    #[test]
    fn paths_print_like_python_path() {
        assert_eq!(normalize(Path::new("a//b/./c/")), PathBuf::from("a/b/c"));
        assert_eq!(normalize(Path::new("./")), PathBuf::from("."));
    }
}
