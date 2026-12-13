use std::fs;
use std::path::{Path, PathBuf};

use super::resolve;
use crate::Error;

fn folder(base: &Path, relative: &str) -> PathBuf {
    let path = base.join(relative);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn local_paths_are_exact_and_must_exist() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let left = folder(root, "a/projeto");
    let right = folder(root, "b/projeto");
    let key = resolve(root, &left).expect("pasta local identificada");
    assert_eq!(key.len(), 64);
    assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(key, resolve(root, &left.join("../projeto")).unwrap());
    assert_ne!(key, resolve(root, &right).unwrap());
    assert_ne!(key, resolve(root, &folder(&left, "sub")).unwrap());

    let file = left.join("privado");
    fs::write(&file, "").unwrap();
    for invalid in [Path::new("."), &file, &left.join("ausente")] {
        assert!(matches!(resolve(root, invalid), Err(Error::UnknownProject)));
    }
}

fn git(dir: &Path, args: &[&str]) {
    let result = super::git(dir)
        .args([
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "user.name=Teste",
            "-c",
            "core.hooksPath=hooks-vazios",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "Git de teste");
}

fn repository(base: &Path, name: &str, urls: &[&str]) -> PathBuf {
    use std::io::Write;

    let repo = folder(base, name);
    git(&repo, &["init", "--template="]);
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(repo.join(".git/config"))
        .unwrap();
    for url in urls {
        writeln!(config, "[remote \"origin\"]\n\turl = \"{url}\"").unwrap();
    }
    repo
}

#[test]
fn git_worktrees_share_the_local_root_even_without_an_origin() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let repo = repository(root, "raiz", &[]);
    git(&repo, &["commit", "--allow-empty", "-m", "início"]);
    git(&repo, &["worktree", "add", "--detach", "../cópia"]);
    let key = resolve(root, &repo).unwrap();
    assert_eq!(key, resolve(root, &folder(root, "cópia/src")).unwrap());
    assert_ne!(
        key,
        resolve(root, &repository(root, "outra/raiz", &[])).unwrap()
    );
    fs::write(folder(root, "inválido").join(".git"), "gitdir: ausente").unwrap();
    assert!(matches!(
        resolve(root, &root.join("inválido")),
        Err(Error::UnknownProject)
    ));
}

#[test]
fn origin_relative_scp_names_are_scoped_to_the_remote_user() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let key = |name: &str, url: &str| resolve(root, &repository(root, name, &[url])).unwrap();
    let ana = key("ana", "ana@host:time/app.git");
    let bia = key("bia", "bia@host:time/app.git");
    let common = key("comum", "git@host:time/app.git");
    assert_ne!(ana, bia);
    assert_ne!(ana, common);
    assert_eq!(ana, key("outra-ana", "ana@host:time/app"));
    assert_eq!(common, key("https", "https://host/time/app"));
    assert_eq!(common, key("ssh", "ssh://git@host/time/app.git"));
    assert_ne!(common, key("implícito", "host:time/app.git"));
}

#[test]
fn origin_shares_only_unambiguous_clones() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let key = |folder: &str, urls: &[&str]| resolve(root, &repository(root, folder, urls)).unwrap();
    let https = "https://usuario:exemplo@GIT.example:443/time/Projeto.git";
    let ssh = "git@git.example:time/Projeto";
    let base = key("https", &[https]);
    assert_eq!(base, key("ssh", &[ssh]));
    assert_eq!(
        base,
        key("explícita", &["ssh://git@git.example:22/time/Projeto.git/"])
    );
    let port = key("porta", &["ssh://git@git.example:2222/time/Projeto.git"]);
    assert_ne!(base, port);
    assert_ne!(
        port,
        key(
            "outra-porta",
            &["ssh://git@git.example:2223/time/Projeto.git"]
        )
    );
    assert_ne!(base, key("fork", &["git@git.example:pessoa/Projeto.git"]));
    assert_ne!(base, key("caixa", &["git@git.example:time/projeto.git"]));
    assert_ne!(base, key("outro", &["git@outro.example:time/Projeto.git"]));
    for (i, origins) in [
        vec![https, ssh],
        vec!["../time/Projeto"],
        vec!["file:///time/Projeto"],
        vec!["https://git.example/time/../Projeto"],
        vec!["https://git.example/time/Projeto?chave=exemplo"],
        vec!["git@git.example:time/Projeto#outro"],
    ]
    .iter()
    .enumerate()
    {
        let first = key(&format!("a/{i}"), origins);
        assert_ne!(base, first);
        assert_ne!(first, key(&format!("b/{i}"), origins));
    }
}

#[test]
fn binding_fixes_the_target_until_explicit_removal() {
    use super::{bind, unbind};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = folder(root, "origem");
    let target = folder(root, "destino");
    let other = folder(root, "outra");
    let original = resolve(root, &source).unwrap();
    let shared = resolve(root, &target).unwrap();

    bind(root, &source, &target).expect("vínculo explícito");
    assert_eq!(resolve(root, &source).unwrap(), shared);
    bind(root, &source, &target).expect("vínculo idempotente");
    assert!(matches!(bind(root, &source, &other), Err(Error::Conflict)));
    assert!(matches!(bind(root, &target, &source), Err(Error::Conflict)));
    assert!(matches!(bind(root, &target, &other), Err(Error::Conflict)));
    assert!(matches!(bind(root, &other, &source), Err(Error::Conflict)));
    assert!(matches!(bind(root, &other, &other), Err(Error::Conflict)));
    assert_eq!(resolve(root, &source).unwrap(), shared);

    let note = folder(root, &format!("private/{shared}/note-1")).join("conteúdo");
    fs::write(&note, "decisão").unwrap();
    unbind(root, &source).unwrap();
    unbind(root, &source).expect("desvínculo idempotente");
    assert_eq!(resolve(root, &source).unwrap(), original);
    assert_eq!(resolve(root, &target).unwrap(), shared);
    assert!(matches!(bind(root, &target, &other), Err(Error::Conflict)));
    assert_eq!(fs::read_to_string(note).unwrap(), "decisão");

    let repo = repository(root, "git", &["git@git.example:time/destino"]);
    assert!(matches!(bind(root, &repo, &target), Err(Error::Invalid)));
    bind(root, &source, &repo).unwrap();
    let fixed = resolve(root, &repo).unwrap();
    assert_eq!(resolve(root, &source).unwrap(), fixed);
    git(
        &repo,
        &[
            "remote",
            "set-url",
            "origin",
            "git@git.example:outro/destino",
        ],
    );
    assert_ne!(resolve(root, &repo).unwrap(), fixed);
    assert_eq!(resolve(root, &source).unwrap(), fixed);

    git(&source, &["init", "--template="]);
    assert!(matches!(resolve(root, &source), Err(Error::Conflict)));
    assert_eq!(super::bound_target(root, &source).unwrap(), fixed);
    unbind(root, &source).unwrap();
    assert_ne!(resolve(root, &source).unwrap(), fixed);
}

#[test]
fn invalid_git_marker_cannot_inherit_the_outer_repository() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let repo = repository(root, "externo", &["git@git.example:time/projeto.git"]);
    let nested = folder(&repo, "interno");
    folder(&nested, ".git");
    assert!(matches!(resolve(root, &nested), Err(Error::UnknownProject)));
}

#[test]
fn nested_target_cannot_create_an_indirect_binding_after_git_init() {
    use super::{bind, unbind};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = folder(root, "origem");
    let target = folder(root, "destino");
    let other = folder(root, "outra");
    bind(root, &source, &target).unwrap();
    git(&source, &["init", "--template="]);
    let nested = folder(&source, "sub");
    assert!(matches!(bind(root, &other, &nested), Err(Error::Conflict)));
    assert!(matches!(resolve(root, &nested), Err(Error::Conflict)));
    unbind(root, &source).unwrap();
    bind(root, &other, &nested).unwrap();
    assert_eq!(
        resolve(root, &other).unwrap(),
        resolve(root, &source).unwrap()
    );
}
