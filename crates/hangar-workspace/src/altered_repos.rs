//! Os repositórios que uma sessão alterou: o da pasta dela (worktree do agente e cwd) e os que ela
//! escreveu fora dali, lidos do marcador que o hook grava a cada escrita. "Alterou" é working tree suja
//! ou commits à frente da base; o escrito que ficou limpo continua, apagado.
use crate::{Result, folder_state::{self, git_root}, git, process::run, real, worktrees};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(8);
/// Bases locais tentadas depois da gravada na criação da branch e das principais do remoto.
const LOCAL_BASES: &[&str] = &["develop", "main", "master"];
/// Pasta do marcador do hook `state-hook` (`hangar-agent-hooks`), ao lado de `.hangar-state`.
pub const WRITES_DIR: &str = ".hangar-writes";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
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
        if repo.primary { primary = json!(repo); }
        if let Some(dim) = shown(repo.files, repo.ahead, *was_written) {
            repo.dim = dim;
            out.push(json!(repo));
        }
    }
    Ok(json!({"repos": out, "primary": primary}))
}

fn read(root: &Path) -> Result<Repo> {
    let status = folder_state::status(root)?;
    let root_text = root.to_string_lossy().into_owned();
    // A mesma conta da linha da lista, com o cache dela.
    let diff = git::summary(Some(&root_text), true);
    let ahead = if status.tracked { status.ahead } else { ahead_of_base(root, status.branch.as_deref()) };
    let main = worktrees::main_repo_of(&root_text);
    let name = Path::new(&main).file_name().map_or_else(|| main.clone(), |n| n.to_string_lossy().into_owned());
    Ok(Repo {
        name, branch: status.branch.clone(), added: diff["added"].as_u64().unwrap_or(0), removed: diff["removed"].as_u64().unwrap_or(0),
        files: status.untracked + status.changed_beyond_eol(root)?, ahead, root: root_text, primary: false, dim: false,
    })
}

/// Sem upstream, os commits que a base não tem: a gravada na criação da branch, depois as principais do remoto e as
/// locais (a própria branch não é base dela).
fn ahead_of_base(root: &Path, branch: Option<&str>) -> u64 {
    let recorded = branch.and_then(|b| run(root, &["config", "--get", &format!("branch.{b}.hangar-base")], TIMEOUT).ok())
        .filter(|out| out.code == 0).map(|out| out.stdout.trim().to_owned()).filter(|base| !base.is_empty());
    recorded.into_iter().chain(git::MAINLINES.iter().chain(LOCAL_BASES).map(|base| (*base).to_owned()))
        .filter(|base| branch.is_none_or(|b| b != base))
        .find_map(|base| {
            let out = run(root, &["rev-list", "--count", &format!("{base}..HEAD")], TIMEOUT).ok()?;
            (out.code == 0).then(|| out.stdout.trim().parse().ok()).flatten()
        })
        .unwrap_or(0)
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
    fn commits_ahead_count_from_the_base_the_branch_was_created_from() {
        let base = tempfile::tempdir().unwrap();
        let dir = repo(&real(base.path()), "r");
        for (branch, file) in [("feature", "b.txt"), ("nova", "c.txt")] {
            git(&dir, &["switch", "-qc", branch]);
            std::fs::write(dir.join(file), "x\n").unwrap();
            git(&dir, &["add", file]);
            git(&dir, &["commit", "-qm", file]);
        }
        assert_eq!(read(&dir).unwrap().ahead, 2, "sem base gravada, conta da main");
        git(&dir, &["config", "branch.nova.hangar-base", "feature"]);
        assert_eq!(read(&dir).unwrap().ahead, 1, "a base gravada na criação vence a main");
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
