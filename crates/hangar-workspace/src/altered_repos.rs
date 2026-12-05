//! Os repositórios que uma sessão alterou: o da pasta dela (worktree do agente e cwd) e os que ela
//! escreveu fora dali, lidos do marcador que o hook grava a cada escrita. "Alterou" é working tree suja
//! ou commits à frente da base; o escrito que ficou limpo continua, apagado.
use crate::{Result, folder_state::git_root, process::run, real, unavailable, worktrees};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Com a máquina ocupada um `git status` passa de 2 s sem nada errado.
const TIMEOUT: Duration = Duration::from_secs(8);
/// Base da branch sem upstream, na ordem de preferência.
const BASES: &[&str] = &["origin/HEAD", "origin/develop", "origin/main", "develop", "main"];
/// Pasta do marcador do hook `state-hook` (`hangar-agent-hooks`), ao lado de `.hangar-state`.
pub const WRITES_DIR: &str = ".hangar-writes";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repo {
    pub root: String,
    /// O repositório de origem: numa worktree, o principal.
    pub name: String,
    pub branch: Option<String>,
    pub added: u64,
    pub removed: u64,
    /// Arquivos mudados ou novos na working tree.
    pub files: u64,
    pub ahead: u64,
    /// O da worktree do agente (`git_cwd`), que a janela de Git da sessão abre.
    pub primary: bool,
    pub dim: bool,
}

impl Repo {
    fn to_json(&self) -> Value {
        json!({"root": self.root, "name": self.name, "branch": self.branch, "added": self.added,
            "removed": self.removed, "files": self.files, "ahead": self.ahead, "primary": self.primary, "dim": self.dim})
    }
}

/// Fica na lista com mudança na working tree ou commit à frente; sem isso, só o escrito pela sessão, apagado.
/// `None`: fora.
pub fn shown(files: u64, ahead: u64, written: bool) -> Option<bool> {
    if files > 0 || ahead > 0 {
        Some(false)
    } else {
        written.then_some(true)
    }
}

/// O marcador das escritas de um transcript do Claude (`<config>/projects/<pasta>/<sid>.jsonl`).
pub fn marker_of(jsonl: &Path) -> Option<PathBuf> {
    let projects = jsonl.parent()?.parent()?;
    if projects.file_name()? != "projects" {
        return None;
    }
    let sid = jsonl.file_stem()?.to_str()?;
    Some(projects.parent()?.join(WRITES_DIR).join(format!("{sid}.json")))
}

/// Raízes gravadas no marcador, na ordem da primeira escrita; marcador ausente ou ilegível é lista vazia.
pub fn written_roots(marker: &Path) -> Vec<String> {
    std::fs::read(marker).ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|v| v["roots"].as_array().map(|roots| roots.iter().filter_map(Value::as_str).map(str::to_owned).collect()))
        .unwrap_or_default()
}

/// Os repositórios de `dirs` (worktree do agente primeiro, depois o cwd) e das escritas, sem repetir, em ordem
/// estável. `primary` é o da primeira pasta, mesmo limpo: sem nada alterado, o painel mostra ele.
pub fn altered(dirs: &[String], jsonl: Option<&str>) -> Result<Value> {
    let written: Vec<PathBuf> = jsonl.and_then(|j| marker_of(Path::new(j))).map(|m| written_roots(&m)).unwrap_or_default()
        .iter().filter_map(|w| git_root(&real(Path::new(w)))).collect();
    let mut roots: Vec<(PathBuf, bool)> = Vec::new();
    for dir in dirs.iter().filter(|d| !d.is_empty()) {
        if let Some(root) = git_root(&real(Path::new(dir))) && !roots.iter().any(|(r, _)| *r == root) {
            roots.push((root, false));
        }
    }
    for root in written {
        match roots.iter_mut().find(|(r, _)| *r == root) {
            Some(entry) => entry.1 = true,
            None => roots.push((root, true)),
        }
    }
    let mut out = Vec::new();
    let mut primary = Value::Null;
    for (n, (root, was_written)) in roots.iter().enumerate() {
        let mut repo = match read(root) {
            Ok(repo) => repo,
            // A pasta da sessão sem leitura é falha da consulta; a de uma escrita antiga (apagada, travada) só sai.
            Err(e) if n == 0 && !was_written => return Err(e),
            Err(_) => continue,
        };
        repo.primary = n == 0 && !dirs.is_empty();
        if repo.primary { primary = repo.to_json(); }
        if let Some(dim) = shown(repo.files, repo.ahead, *was_written) {
            repo.dim = dim;
            out.push(repo.to_json());
        }
    }
    Ok(json!({"repos": out, "primary": primary}))
}

fn read(root: &Path) -> Result<Repo> {
    let status = run(root, &["status", "--porcelain=v2", "--branch", "--untracked-files=normal"], TIMEOUT)?;
    if status.code != 0 {
        return Err(unavailable(status.reason("git status falhou")));
    }
    let parsed = Status::parse(&status.stdout);
    let (added, removed) = numstat(root);
    let ahead = match parsed.ahead {
        Some(ahead) => ahead,
        None => ahead_of_base(root, parsed.branch.as_deref()),
    };
    let root_text = root.to_string_lossy().into_owned();
    let main = worktrees::main_repo_of(&root_text);
    let name = Path::new(&main).file_name().map_or_else(|| main.clone(), |n| n.to_string_lossy().into_owned());
    Ok(Repo { root: root_text, name, branch: parsed.branch, added, removed, files: parsed.files, ahead, primary: false, dim: false })
}

fn numstat(root: &Path) -> (u64, u64) {
    let Ok(out) = run(root, &["diff", "--numstat", "HEAD"], TIMEOUT) else { return (0, 0) };
    if out.code != 0 { return (0, 0); }
    let nums = crate::git::numstat(&out.stdout);
    (nums.values().map(|v| v.0).sum(), nums.values().map(|v| v.1).sum())
}

/// Sem upstream, os commits que a primeira base existente não tem (a própria branch não é base dela).
fn ahead_of_base(root: &Path, branch: Option<&str>) -> u64 {
    BASES.iter().filter(|base| branch.is_none_or(|b| b != **base))
        .find_map(|base| {
            let out = run(root, &["rev-list", "--count", &format!("{base}..HEAD")], TIMEOUT).ok()?;
            (out.code == 0).then(|| out.stdout.trim().parse().ok()).flatten()
        })
        .unwrap_or(0)
}

#[derive(Default)]
struct Status {
    branch: Option<String>,
    /// `Some` só com upstream presente (`branch.ab`).
    ahead: Option<u64>,
    files: u64,
}

impl Status {
    fn parse(out: &str) -> Self {
        let mut s = Self::default();
        for line in out.lines() {
            if let Some(head) = line.strip_prefix("# branch.head ") {
                s.branch = (head != "(detached)").then(|| head.to_owned());
            } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
                s.ahead = Some(ab.split_whitespace().next().and_then(|a| a.strip_prefix('+')).and_then(|a| a.parse().ok()).unwrap_or(0));
            } else if ["1 ", "2 ", "u ", "? "].iter().any(|p| line.starts_with(p)) {
                s.files += 1;
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C").arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn repo(base: &Path, name: &str) -> PathBuf {
        let dir = base.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-qm", "um"]);
        dir
    }

    #[test]
    fn changed_or_ahead_is_shown_and_a_clean_write_stays_dimmed() {
        assert_eq!(shown(2, 0, false), Some(false));
        assert_eq!(shown(0, 1, false), Some(false), "commit à frente da base conta depois do commit");
        assert_eq!(shown(0, 0, true), Some(true), "escrito e limpo fica apagado");
        assert_eq!(shown(0, 0, false), None, "a pasta limpa da sessão sai da lista");
    }

    #[test]
    fn marker_sits_beside_the_state_markers_of_the_account() {
        let jsonl = Path::new("/c/conta/projects/-home-x/abc-123.jsonl");
        assert_eq!(marker_of(jsonl), Some(PathBuf::from("/c/conta/.hangar-writes/abc-123.json")));
        assert_eq!(marker_of(Path::new("/c/.codex/sessions/2026/r.jsonl")), None, "rollout do Codex não tem marcador");
    }

    #[test]
    fn session_folder_and_writes_merge_without_repeating() {
        let base = tempfile::tempdir().unwrap();
        let base_path = real(base.path());
        let (own, other, clean) = (repo(&base_path, "own"), repo(&base_path, "other"), repo(&base_path, "clean"));
        std::fs::write(own.join("a.txt"), "a\nb\n").unwrap();
        // Ramo sem upstream com um commit além da main: aparece mesmo com a working tree limpa.
        git(&other, &["switch", "-qc", "feat"]);
        std::fs::write(other.join("b.txt"), "b\n").unwrap();
        git(&other, &["add", "b.txt"]);
        git(&other, &["commit", "-qm", "dois"]);
        let projects = base_path.join("conta/projects/p");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::create_dir_all(base_path.join("conta").join(WRITES_DIR)).unwrap();
        let roots = json!({"roots": [other.join("b.txt").to_string_lossy(), own.to_string_lossy(), clean.to_string_lossy()]});
        std::fs::write(base_path.join("conta").join(WRITES_DIR).join("s.json"), roots.to_string()).unwrap();
        let jsonl = projects.join("s.jsonl").to_string_lossy().into_owned();
        let own_text = own.to_string_lossy().into_owned();
        let got = altered(&[own_text.clone(), own_text], Some(&jsonl)).unwrap();
        let list: Vec<(String, u64, u64, u64, bool, bool)> = got["repos"].as_array().unwrap().iter().map(|r| (
            r["name"].as_str().unwrap().to_owned(), r["added"].as_u64().unwrap(), r["files"].as_u64().unwrap(),
            r["ahead"].as_u64().unwrap(), r["primary"].as_bool().unwrap(), r["dim"].as_bool().unwrap())).collect();
        assert_eq!(list, vec![
            ("own".into(), 1, 1, 0, true, false),
            ("other".into(), 0, 0, 1, false, false),
            ("clean".into(), 0, 0, 0, false, true),
        ]);
        assert_eq!(got["primary"]["name"], "own");
    }
}
