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
/// Repositórios lidos ao mesmo tempo: a sessão que escreveu em muitos não espera um depois do outro.
const PARALLEL: usize = 8;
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
    /// Destes, os novos que o Git ainda não acompanha.
    pub untracked: u64,
    pub ahead: u64,
    /// O da worktree do agente (`git_cwd`), que a janela de Git da sessão abre; o do cwd, quando ela não existe, fica sem.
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

/// Os repositórios da pasta da sessão e das escritas, sem repetir, em ordem estável. A pasta da sessão é a primeira de
/// `dirs` que existe e está num repositório (a worktree do agente, senão o cwd): o checkout de abertura, com o agente numa
/// worktree, só entra se a sessão escreveu nele. `primary` é o dela, mesmo limpo: sem nada alterado, o painel mostra ele.
pub fn altered(dirs: &[String], jsonl: Option<&str>) -> Result<Value> {
    // A pasta apagada sairia no repositório que a continha; só a primeira (a da janela de Git da sessão) a abre.
    let found = dirs.iter().enumerate().filter(|(_, d)| !d.is_empty() && Path::new(d).exists())
        .find_map(|(n, d)| git_root(&real(Path::new(d))).map(|root| (root, n == 0)));
    let (own, opens) = (found.as_ref().map(|(root, _)| root.clone()), found.is_some_and(|(_, first)| first));
    // Escrita numa pasta que já não existe (worktree apagada) sai: subir dela acharia o repositório que a continha.
    let written: Vec<PathBuf> = jsonl.and_then(|j| marker_of(Path::new(j))).map(|m| written_roots(&m)).unwrap_or_default()
        .iter().map(Path::new).filter(|w| w.exists()).filter_map(|w| git_root(&real(w))).collect();
    let mut roots: Vec<(PathBuf, bool)> = own.iter().map(|root| (root.clone(), false)).collect();
    for root in written {
        match roots.iter_mut().find(|(r, _)| *r == root) {
            Some(entry) => entry.1 = true,
            None => roots.push((root, true)),
        }
    }
    let mut reads: Vec<Option<Result<Repo>>> = Vec::with_capacity(roots.len());
    for chunk in roots.chunks(PARALLEL) {
        std::thread::scope(|scope| {
            let running: Vec<_> = chunk.iter().map(|(root, _)| scope.spawn(move || read(root))).collect();
            reads.extend(running.into_iter().map(|thread| thread.join().ok()));
        });
    }
    let mut out = Vec::new();
    let mut primary = Value::Null;
    for (n, ((_, was_written), read)) in roots.iter().zip(reads).enumerate() {
        let is_own = n == 0 && own.is_some();
        let mut repo = match read {
            Some(Ok(repo)) => repo,
            // A pasta da sessão sem leitura é falha da consulta; a de uma escrita antiga (travada) só sai.
            Some(Err(e)) if is_own && !was_written => return Err(e),
            _ => continue,
        };
        repo.primary = is_own && opens;
        if is_own { primary = json!(repo); }
        if let Some(dim) = shown(repo.files, repo.ahead, *was_written) {
            repo.dim = dim;
            out.push(json!(repo));
        }
    }
    Ok(json!({"repos": out, "primary": primary}))
}

fn read(root: &Path) -> Result<Repo> {
    let status = folder_state::status(root, true)?;
    let root_text = root.to_string_lossy().into_owned();
    // A mesma conta da linha da lista, com o cache dela.
    let diff = git::summary(Some(&root_text), true);
    // Contra a base, não o upstream: a branch publicada com commits fora da base continua alterada.
    let ahead = ahead_of_base(root, status.branch.as_deref());
    let main = worktrees::main_repo_of(&root_text);
    let name = Path::new(&main).file_name().map_or_else(|| main.clone(), |n| n.to_string_lossy().into_owned());
    Ok(Repo {
        name, branch: status.branch.clone(), added: diff["added"].as_u64().unwrap_or(0), removed: diff["removed"].as_u64().unwrap_or(0),
        files: status.untracked + status.changed_beyond_eol(root)?, untracked: status.untracked, ahead, root: root_text, primary: false, dim: false,
    })
}

/// Os commits que a base não tem: a gravada na criação da branch (a local, senão a do remoto, como na criação); sem ela, a
/// mais próxima entre as principais do remoto e as locais (a própria branch não é base dela).
fn ahead_of_base(root: &Path, branch: Option<&str>) -> u64 {
    let count = |base: &str| {
        let out = run(root, &["rev-list", "--count", &format!("{base}..HEAD")], TIMEOUT).ok()?;
        (out.code == 0).then(|| out.stdout.trim().parse().ok()).flatten()
    };
    let recorded = branch.and_then(|b| run(root, &["config", "--get", &format!("branch.{b}.hangar-base")], TIMEOUT).ok())
        .filter(|out| out.code == 0).map(|out| out.stdout.trim().to_owned()).filter(|base| !base.is_empty());
    let from_recorded = recorded.and_then(|base| count(&base).or_else(|| count(&git::remote_ref(root, &base).ok()?)));
    // A menor contagem: com `origin/HEAD` na master, a develop limpa não fica com os commits dela "à frente".
    from_recorded.or_else(|| git::MAINLINES.iter().chain(LOCAL_BASES).copied().filter(|base| branch != Some(*base)).filter_map(&count).min())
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
    fn a_recorded_base_that_only_exists_on_the_remote_is_read_from_the_remote() {
        let base = tempfile::tempdir().unwrap();
        let path = real(base.path());
        let dir = repo(&path, "r");
        let remote = path.join("remote.git");
        git(&path, &["init", "-q", "--bare", remote.to_str().unwrap()]);
        git(&dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&dir, &["push", "-q", "origin", "main"]);
        git(&dir, &["switch", "-qc", "base"]);
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        git(&dir, &["add", "b.txt"]);
        git(&dir, &["commit", "-qm", "b"]);
        git(&dir, &["push", "-q", "origin", "base"]);
        git(&dir, &["switch", "-q", "--no-track", "-c", "nova", "origin/base"]);
        git(&dir, &["branch", "-qD", "base"]);
        git(&dir, &["config", "branch.nova.hangar-base", "base"]);
        assert_eq!(read(&dir).unwrap().ahead, 0, "a base gravada pelo nome curto é a do remoto, não a main");
        std::fs::write(dir.join("c.txt"), "c\n").unwrap();
        git(&dir, &["add", "c.txt"]);
        git(&dir, &["commit", "-qm", "c"]);
        assert_eq!(read(&dir).unwrap().ahead, 1);
    }

    #[test]
    fn files_count_each_new_file_and_skip_line_ending_only_changes() {
        let base = tempfile::tempdir().unwrap();
        let dir = repo(&real(base.path()), "r");
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        git(&dir, &["add", "b.txt"]);
        git(&dir, &["commit", "-qm", "b"]);
        std::fs::write(dir.join("a.txt"), "a\r\n").unwrap();
        std::fs::write(dir.join("b.txt"), "mudou\n").unwrap();
        std::fs::create_dir_all(dir.join("nova")).unwrap();
        for n in 1..=3 { std::fs::write(dir.join(format!("nova/{n}.txt")), "x\n").unwrap(); }
        let dirty = read(&dir).unwrap();
        assert_eq!((dirty.files, dirty.untracked), (4, 3), "três arquivos da pasta nova e o b.txt; o a.txt só mudou o fim de linha");
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-qm", "tudo"]);
        git(&dir, &["mv", "b.txt", "c.txt"]);
        assert_eq!(read(&dir).unwrap().files, 1, "rename sem mudança de conteúdo conta");
    }

    #[test]
    fn without_a_recorded_base_the_closest_mainline_counts() {
        let base = tempfile::tempdir().unwrap();
        let path = real(base.path());
        let dir = repo(&path, "r");
        let remote = path.join("remote.git");
        git(&path, &["init", "-q", "--bare", remote.to_str().unwrap()]);
        git(&dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&dir, &["switch", "-qc", "develop"]);
        for file in ["d1.txt", "d2.txt"] {
            std::fs::write(dir.join(file), "d\n").unwrap();
            git(&dir, &["add", file]);
            git(&dir, &["commit", "-qm", file]);
        }
        git(&dir, &["push", "-q", "origin", "main", "develop"]);
        git(&dir, &["remote", "set-head", "origin", "main"]);
        git(&dir, &["switch", "-qc", "feat"]);
        std::fs::write(dir.join("f.txt"), "f\n").unwrap();
        git(&dir, &["add", "f.txt"]);
        git(&dir, &["commit", "-qm", "f"]);
        assert_eq!(read(&dir).unwrap().ahead, 1, "com origin/HEAD na main, a develop está mais perto");
    }

    #[test]
    fn the_cwd_repo_shown_when_the_agent_worktree_is_gone_does_not_open_the_session_git() {
        let base = tempfile::tempdir().unwrap();
        let path = real(base.path());
        let own = repo(&path, "own");
        let gone = path.join("worktree-apagada").to_string_lossy().into_owned();
        let got = altered(&[gone, own.to_string_lossy().into_owned()], None).unwrap();
        assert_eq!(got["primary"]["name"], "own");
        assert_eq!(got["primary"]["primary"], false, "a janela de Git da sessão abriria a pasta apagada");
        let own_text = own.to_string_lossy().into_owned();
        assert_eq!(altered(&[own_text.clone(), own_text], None).unwrap()["primary"]["primary"], true);
    }

    #[test]
    fn a_folder_outside_git_has_no_session_repo_and_a_gone_write_is_left_out() {
        let base = tempfile::tempdir().unwrap();
        let base_path = real(base.path());
        let (written, plain) = (repo(&base_path, "written"), base_path.join("plain"));
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(written.join("a.txt"), "mudou\n").unwrap();
        let gone = written.join(".claude/worktrees/feat");
        std::fs::create_dir_all(base_path.join("conta/projects/p")).unwrap();
        std::fs::create_dir_all(base_path.join("conta").join(WRITES_DIR)).unwrap();
        let roots = json!({"roots": [gone.to_string_lossy(), written.to_string_lossy()]});
        std::fs::write(base_path.join("conta").join(WRITES_DIR).join("s.json"), roots.to_string()).unwrap();
        let jsonl = base_path.join("conta/projects/p/s.jsonl").to_string_lossy().into_owned();
        let got = altered(&[plain.to_string_lossy().into_owned()], Some(&jsonl)).unwrap();
        let repos = got["repos"].as_array().unwrap();
        assert_eq!(repos.len(), 1, "a worktree apagada não vira o repositório que a continha: {repos:?}");
        assert_eq!(repos[0]["name"], "written");
        assert_eq!(repos[0]["primary"], false, "escrita não é a pasta da sessão");
        assert!(got["primary"].is_null());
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
