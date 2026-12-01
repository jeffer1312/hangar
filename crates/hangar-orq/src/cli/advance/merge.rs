//! O merge do commit conferido na linha principal. Conflito posicional num arquivo aditivo
//! declarado (`Aditivos:` do `## Projeto`) vira união dos dois lados, aceita só quando o conteúdo a
//! prova; qualquer outro desfaz o merge.
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};

use hangar_core::orq_codec::codec;
use hangar_core::orq_codec::integers::Integer;
use hangar_core::pycompat::{fnmatch, py};

use crate::cli::process::{self, Ended};
use crate::cli::{Failure, project, run};

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new("`([^`]+)`").expect("regex fixa"));

/// Os arquivos em conflito e o porquê (vazio quando nem houve união a tentar).
pub(super) type Conflict = (Vec<String>, String);

enum Resolved {
    /// A união foi provada e commitada; os arquivos que ela resolveu.
    Committed(Vec<String>),
    Conflict(Conflict),
}

/// `git merge --no-ff` do commit conferido. `None`: mesclado (conflitos aditivos resolvidos);
/// senão os arquivos em conflito e o porquê, com o merge desfeito.
pub(super) fn merge(d: &Path, repo: &str, n: &Integer, hash: &str, timeout: Duration) -> Result<Option<Conflict>, Failure> {
    let before = process::git(repo, &["status", "--porcelain"])?;
    let short = super::head(hash, 12);
    let mut command = Command::new("git");
    command.args(["-C", repo, "merge", "--no-ff", "-m", &format!("Merge Task {n} ({short})"), hash]);
    let (ended, out, err) = process::captured(&mut command, timeout)?;
    let status = match ended {
        Ended::Exited(status) => status,
        Ended::TimedOut => {
            abort_merge(repo)?;
            undo_killed_merge(repo, &before)?;
            return Err(Failure::Orq(format!(
                "git merge {short}: timed out after {}s, killed and aborted",
                timeout.as_secs()
            )));
        }
    };
    if status.success() {
        return Ok(None);
    }
    // O checkout da pessoa nunca fica no meio de um merge.
    match resolve(d, repo, hash, &out, &err, timeout) {
        Ok(Resolved::Committed(files)) => {
            let text = format!("T{n}: additive conflict in {} resolved by union, proven by content", files.join(", "));
            run::journal_append(d, &text)?;
            Ok(None)
        }
        Ok(Resolved::Conflict(conflict)) => {
            abort_merge(repo)?;
            Ok(Some(conflict))
        }
        Err(failure) => {
            abort_merge(repo)?;
            Err(failure)
        }
    }
}

/// O merge que parou: conflito (aditivo ou não) ou recusa sem conflito (hash ruim, hook).
fn resolve(d: &Path, repo: &str, hash: &str, out: &str, err: &str, timeout: Duration) -> Result<Resolved, Failure> {
    let files: Vec<String> =
        process::git(repo, &["diff", "--name-only", "--diff-filter=U"])?.lines().map(str::to_owned).collect();
    if files.is_empty() {
        let said = if err.is_empty() { out } else { err };
        return Err(Failure::Orq(format!("git merge {}: {}", super::head(hash, 12), super::head(py::strip(said), 300))));
    }
    let patterns = additive_patterns(d)?;
    let others: Vec<String> = files
        .iter()
        .filter(|f| !patterns.iter().any(|p| p.is_match(&fnmatch::normcase(f))))
        .cloned()
        .collect();
    if !others.is_empty() {
        return Ok(Resolved::Conflict((others, String::new())));
    }
    let mut whys = Vec::new();
    for file in &files {
        if let Some(why) = union_resolve(repo, file)? {
            whys.push(why);
        }
    }
    if !whys.is_empty() {
        return Ok(Resolved::Conflict((files, whys.join("; "))));
    }
    git_bounded(repo, &["commit", "--no-edit"], timeout)?;
    Ok(Resolved::Committed(files))
}

/// Os padrões do `Aditivos:`; padrão que não compila recusa, nunca vira "nenhum aditivo".
fn additive_patterns(d: &Path) -> Result<Vec<Regex>, Failure> {
    let cfg = run::config(d)?;
    let Some(plan) = cfg.get("plan").filter(|plan| crate::truthy(plan)) else { return Ok(Vec::new()) };
    additive_files(&project::plan_text(&py::py_str(plan))?)
        .iter()
        .map(|pattern| {
            fnmatch::compile(pattern).map_err(|e| {
                Failure::Orq(format!("additive pattern {} unreadable: {e}", py::py_repr(&json!(pattern))))
            })
        })
        .collect()
}

/// A linha opcional `Aditivos:` do `## Projeto`: globs de arquivos onde as Tasks inserem em âncoras
/// declaradas.
pub(super) fn additive_files(text: &str) -> Vec<String> {
    for line in crate::plan::section(text, "Projeto") {
        if let Some((key, value)) = line.split_once(':')
            && py::strip(key).to_lowercase() == "aditivos"
        {
            return QUOTED.captures_iter(value).map(|c| c[1].to_owned()).collect();
        }
    }
    Vec::new()
}

/// Conflito posicional num arquivo aditivo: os dois lados ficam (`git merge-file --union`), e só
/// entram no índice quando o conteúdo prova a união. `None`: resolvido; senão por que não.
fn union_resolve(repo: &str, path: &str) -> Result<Option<String>, Failure> {
    let side = |stage: u8| -> Result<Option<Vec<u8>>, Failure> {
        let output = Command::new("git")
            .args(["-C", repo, "show", &format!(":{stage}:{path}")])
            .stdin(Stdio::null())
            .output()?;
        Ok(output.status.success().then_some(output.stdout))
    };
    let (base, ours, theirs) = (side(1)?, side(2)?, side(3)?);
    let (Some(ours), Some(theirs)) = (ours, theirs) else {
        return Ok(Some(format!("{path}: deleted on one side, no union")));
    };
    // Sem base: os dois lados criaram o arquivo.
    let base = base.unwrap_or_default();
    let tmp = tempfile::tempdir()?;
    let mut names = Vec::new();
    for (name, bytes) in [("current", &ours), ("base", &base), ("other", &theirs)] {
        let file = tmp.path().join(name);
        fs::write(&file, bytes)?;
        names.push(file);
    }
    let merged = Command::new("git").args(["merge-file", "-p", "--union"]).args(&names).stdin(Stdio::null()).output()?;
    if !merged.status.success() {
        let said = String::from_utf8_lossy(&merged.stderr);
        return Ok(Some(format!("{path}: git merge-file failed ({})", super::head(py::strip(&said), 120))));
    }
    if let Some(why) = prove_additive(path, &base, &ours, &theirs, &merged.stdout) {
        return Ok(Some(why));
    }
    fs::write(Path::new(repo).join(path), &merged.stdout)?;
    process::git(repo, &["add", "--", path])?;
    Ok(None)
}

/// União aceita só pelo conteúdo, contra a base (vazia quando os dois lados criaram o arquivo): um
/// objeto JSON tem exatamente as chaves dos dois lados menos o que algum lado apagou, cada uma com
/// o seu valor; outro arquivo tem exatamente base + as mudanças de cada lado, então a linha velha
/// mantida ao lado da editada é recusada.
pub(super) fn prove_additive(path: &str, base: &[u8], ours: &[u8], theirs: &[u8], merged: &[u8]) -> Option<String> {
    if path.ends_with(".json") { prove_json(path, base, ours, theirs, merged) } else { prove_lines(path, base, ours, theirs, merged) }
}

fn prove_json(path: &str, base: &[u8], ours: &[u8], theirs: &[u8], merged: &[u8]) -> Option<String> {
    let parsed = (|| -> Result<[Value; 4], String> {
        let base = if base.trim_ascii().is_empty() { Value::Object(Map::new()) } else { load(base)? };
        Ok([base, load(ours)?, load(theirs)?, load(merged)?])
    })();
    let [b, o, t, m] = match parsed {
        Ok(values) => values,
        Err(why) => return Some(format!("{path}: the union is not valid JSON ({why})")),
    };
    let (Some(b), Some(o), Some(t), Some(m)) = (b.as_object(), o.as_object(), t.as_object(), m.as_object()) else {
        return Some(format!("{path}: not a JSON object"));
    };
    let deleted = |key: &str, side: &Map<String, Value>| b.contains_key(key) && !side.contains_key(key);
    let want: BTreeSet<&str> =
        o.keys().chain(t.keys()).map(String::as_str).filter(|k| !deleted(*k, o) && !deleted(*k, t)).collect();
    let got: BTreeSet<&str> = m.keys().map(String::as_str).collect();
    if got != want {
        let differ: Vec<&str> = got.symmetric_difference(&want).copied().collect();
        return Some(format!("{path}: keys {} differ from both sides' changes", repr(&differ)));
    }
    let changed: BTreeSet<&str> = m
        .iter()
        .filter(|(k, v)| o.get(*k).is_some_and(|x| x != *v) || t.get(*k).is_some_and(|x| x != *v))
        .map(|(k, _)| k.as_str())
        .collect();
    (!changed.is_empty()).then(|| format!("{path}: values changed for {}", repr(&changed.into_iter().collect::<Vec<_>>())))
}

fn prove_lines(path: &str, base: &[u8], ours: &[u8], theirs: &[u8], merged: &[u8]) -> Option<String> {
    let (b, o, t) = (counts(base), counts(ours), counts(theirs));
    let m = counts(merged);
    let mut want = o;
    for (line, n) in t {
        *want.entry(line).or_default() += n;
    }
    for (line, n) in b {
        *want.entry(line).or_default() -= n;
    }
    want.retain(|_, n| *n > 0);
    if m == want {
        return None;
    }
    let over = |a: &HashMap<String, i64>, b: &HashMap<String, i64>| -> i64 {
        a.iter().map(|(line, n)| (n - b.get(line).copied().unwrap_or(0)).max(0)).sum()
    };
    Some(format!(
        "{path}: the union holds {} line(s) too many and misses {}",
        over(&m, &want),
        over(&want, &m)
    ))
}

/// O `Counter` das linhas, com as quebras do `splitlines` do Python.
fn counts(raw: &[u8]) -> HashMap<String, i64> {
    let text = String::from_utf8_lossy(raw);
    let mut counted = HashMap::new();
    for line in py::splitlines(&text) {
        *counted.entry(line.to_owned()).or_default() += 1;
    }
    counted
}

fn load(raw: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(raw).map_err(|e| e.to_string())?;
    let text = py::strip(text);
    codec::loads(text).ok_or_else(|| {
        serde_json::from_str::<Value>(text).err().map_or_else(|| "JSON inválido".to_owned(), |e| e.to_string())
    })
}

/// `sorted(...)` impresso como lista do Python.
fn repr(keys: &[&str]) -> String {
    py::py_repr(&Value::Array(keys.iter().map(|k| json!(k)).collect()))
}

/// O checkout nunca fica no meio de um merge; o `--abort` que falha é dito, nunca escondido.
fn abort_merge(repo: &str) -> Result<(), Failure> {
    if !process::git_succeeds(repo, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])? {
        return Ok(());
    }
    let output = Command::new("git").args(["-C", repo, "merge", "--abort"]).stdin(Stdio::null()).output()?;
    if !output.status.success() {
        return Err(Failure::Orq(format!("git merge --abort failed, the main line is mid-merge: {}", said(&output))));
    }
    Ok(())
}

/// Merge morto antes de gravar o `MERGE_HEAD` pode deixar arquivos na árvore, onde o `--abort` não
/// alcança.
fn undo_killed_merge(repo: &str, before: &str) -> Result<(), Failure> {
    if process::git(repo, &["status", "--porcelain"])? == before {
        return Ok(());
    }
    let output = Command::new("git").args(["-C", repo, "reset", "--merge"]).stdin(Stdio::null()).output()?;
    if !output.status.success() {
        let left = Command::new("git").args(["-C", repo, "status", "--porcelain"]).stdin(Stdio::null()).output()?;
        let left = String::from_utf8_lossy(&left.stdout);
        return Err(Failure::Orq(format!(
            "git reset --merge failed after a killed merge ({}); the main line is dirty: {}",
            said(&output),
            super::head(py::strip(&left), 600)
        )));
    }
    Ok(())
}

/// `git … -c core.quotePath=false` com prazo: hook que pendura morre com o grupo.
fn git_bounded(repo: &str, args: &[&str], timeout: Duration) -> Result<String, Failure> {
    let mut command = Command::new("git");
    command.args(["-c", "core.quotePath=false", "-C", repo]).args(args);
    match process::captured(&mut command, timeout)? {
        (Ended::Exited(status), out, _) if status.success() => Ok(out),
        (Ended::Exited(_), _, err) => Err(Failure::Orq(format!("git {}: {}", args.join(" "), process::head(&err)))),
        (Ended::TimedOut, _, _) => {
            Err(Failure::Orq(format!("git {}: timed out after {}s, killed", args.join(" "), timeout.as_secs())))
        }
    }
}

/// `(stderr or stdout).strip()[:200]`.
fn said(output: &Output) -> String {
    let err = String::from_utf8_lossy(&output.stderr);
    let text = if err.is_empty() { String::from_utf8_lossy(&output.stdout) } else { err };
    process::head(&text)
}
