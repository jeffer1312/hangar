//! Pacote do git: recusas, ida e volta com o status igual dos dois lados, desfazer e bordas.
#![cfg(unix)]
use hangar_machine_move::git::{self, BranchChange, Export};
use std::{
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::Once,
};

const ID: &str = "t2move";

fn isolate() {
    static ONCE: Once = Once::new();
    // A biblioteca herda o ambiente do processo: sem isto leria a config global da máquina.
    // SAFETY: todo teste chama isto antes de criar thread ou processo, e o Once faz os outros
    // esperarem a gravação: ninguém lê o ambiente enquanto ele muda.
    ONCE.call_once(|| unsafe {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    });
}

fn raw(dir: &Path, args: &[&OsStr]) -> std::process::Output {
    Command::new("git").arg("-C").arg(dir).args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output().unwrap()
}

fn sh(dir: &Path, args: &[&str]) -> Vec<u8> {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let out = raw(dir, &args);
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn text(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(sh(dir, args)).unwrap().trim().to_owned()
}

fn fails(dir: &Path, args: &[&str]) {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    assert!(!raw(dir, &args).status.success(), "git {args:?} deveria falhar");
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn commit(dir: &Path, file: &str, content: &str, message: &str) -> String {
    write(&dir.join(file), content);
    sh(dir, &["add", "--", file]);
    sh(dir, &["commit", "-q", "-m", message]);
    text(dir, &["rev-parse", "HEAD"])
}

fn configure(dir: &Path) {
    sh(dir, &["config", "user.name", "Teste"]);
    sh(dir, &["config", "user.email", "teste@example.invalid"]);
}

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    a: PathBuf,
}

impl World {
    fn new() -> Self {
        isolate();
        let dir = tempfile::Builder::new().prefix("t2-").tempdir().unwrap();
        let root = dir.path().to_owned();
        sh(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        sh(&root, &["clone", "-q", "origin.git", "a"]);
        let a = root.join("a");
        configure(&a);
        write(&a.join("keep.txt"), "keep\n");
        write(&a.join("rename-me.txt"), "rename me, a long enough body for rename detection\n");
        write(&a.join("delete-me.txt"), "delete\n");
        write(&a.join("mm.txt"), "mm\n");
        write(&a.join("script.sh"), "echo hi\n");
        write(&a.join("bin.dat"), [0u8, 159, 146, 150, 0, 1]);
        write(&a.join(".gitignore"), "*.log\n");
        sh(&a, &["add", "-A"]);
        sh(&a, &["commit", "-q", "-m", "base"]);
        sh(&a, &["push", "-q", "-u", "origin", "main"]);
        World { _dir: dir, root, a }
    }

    fn clone(&self, name: &str) -> PathBuf {
        sh(&self.root, &["clone", "-q", "origin.git", name]);
        let b = self.root.join(name);
        configure(&b);
        b
    }

    fn export(&self, from: &Path) -> Export {
        self.export_capped(from, git::MAX_PACKAGE_BYTES).unwrap()
    }

    fn export_capped(&self, from: &Path, cap: u64) -> Result<Export, git::GitError> {
        let out = self.root.join("out");
        fs::create_dir_all(&out).unwrap();
        git::export(from, ID, &out, cap, &[])
    }
}

fn import(b: &Path, export: &Export, dest: &Path) -> Result<git::Imported, git::GitError> {
    git::import(b, &export.bundle, &export.manifest, dest, &mut |_| Ok(()))
}

/// O que não pode mudar num repositório: refs, stash, worktrees, índice e status.
fn repo_state(dir: &Path) -> Vec<Vec<u8>> {
    let index = text(dir, &["rev-parse", "--path-format=absolute", "--git-path", "index"]);
    vec![
        sh(dir, &["for-each-ref", "--format=%(refname) %(objectname)"]),
        sh(dir, &["stash", "list", "--format=%H"]),
        sh(dir, &["worktree", "list", "--porcelain", "-z"]),
        sh(dir, &["status", "--porcelain=v1", "-z"]),
        fs::read(index).unwrap_or_default(),
    ]
}

/// Retrato da pasta fora do .git: nome em bytes, tipo, modo e conteúdo.
fn folder(dir: &Path) -> Vec<(Vec<u8>, u32, Vec<u8>)> {
    let mut all = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name() == Some(OsStr::new(".git")) {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            let name = path.strip_prefix(dir).unwrap().as_os_str().as_bytes().to_vec();
            let content = if meta.file_type().is_symlink() {
                fs::read_link(&path).unwrap().as_os_str().as_bytes().to_vec()
            } else if meta.is_dir() {
                stack.push(path.clone());
                Vec::new()
            } else {
                fs::read(&path).unwrap()
            };
            all.push((name, meta.permissions().mode(), content));
        }
    }
    all.sort();
    all
}

fn status(dir: &Path) -> Vec<u8> {
    sh(dir, &["status", "--porcelain=v1", "-z"])
}

/// O caso da pesquisa: rename e deleção em stage, MM, bit de execução, binário, symlink,
/// arquivo novo em pasta nova, nome fora de UTF-8, ignorado e stash.
fn research_case(a: &Path) {
    write(&a.join("keep.txt"), "stashed\n");
    sh(a, &["stash", "-q"]);
    sh(a, &["mv", "rename-me.txt", "renamed.txt"]);
    sh(a, &["rm", "-q", "delete-me.txt"]);
    write(&a.join("mm.txt"), "staged\n");
    sh(a, &["add", "mm.txt"]);
    write(&a.join("mm.txt"), "staged and then unstaged\n");
    fs::set_permissions(a.join("script.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    write(&a.join("bin.dat"), [0u8, 255, 0, 254, 7]);
    std::os::unix::fs::symlink("keep.txt", a.join("link")).unwrap();
    std::os::unix::fs::symlink("mm.txt", a.join("staged-link")).unwrap();
    sh(a, &["add", "staged-link"]);
    write(&a.join("new/dir/file.txt"), "new\n");
    // O APFS recusa nome fora de UTF-8 (EILSEQ).
    #[cfg(not(target_os = "macos"))]
    write(&a.join(OsStr::from_bytes(b"caf\xe9.txt")), "latin1\n");
    write(&a.join("debug.log"), "ignored\n");
}

#[test]
fn research_case_arrives_with_the_same_status_and_the_source_unchanged() {
    let w = World::new();
    sh(&w.a, &["checkout", "-q", "-b", "feat"]);
    commit(&w.a, "local.txt", "local\n", "local");
    // Commit publicado só num segundo remoto: não conta como publicado.
    sh(&w.root, &["init", "-q", "--bare", "-b", "main", "upstream.git"]);
    sh(&w.a, &["remote", "add", "upstream", "../upstream.git"]);
    sh(&w.a, &["push", "-q", "upstream", "feat"]);
    research_case(&w.a);
    let before = (repo_state(&w.a), folder(&w.a));
    let source_status = status(&w.a);

    let export = w.export(&w.a);

    assert_eq!((repo_state(&w.a), folder(&w.a)), before, "a origem mudou");
    assert_eq!(export.manifest.branch.as_deref(), Some("feat"));
    assert_eq!(export.manifest.tip, text(&w.a, &["rev-parse", "HEAD"]));
    let b = w.clone("b");
    let dest = w.root.join("b-feat");
    let imported = import(&b, &export, &dest).unwrap();
    assert_eq!(imported.change, BranchChange::Created);
    assert_eq!(status(&dest), source_status);
    assert_eq!(text(&dest, &["symbolic-ref", "HEAD"]), "refs/heads/feat");
    assert_eq!(fs::read_link(dest.join("link")).unwrap(), Path::new("keep.txt"));
    assert_ne!(fs::metadata(dest.join("script.sh")).unwrap().permissions().mode() & 0o111, 0);
    assert_eq!(fs::read(dest.join("bin.dat")).unwrap(), [0u8, 255, 0, 254, 7]);
    #[cfg(not(target_os = "macos"))]
    assert!(dest.join(OsStr::from_bytes(b"caf\xe9.txt")).is_file());
    assert!(!dest.join("debug.log").exists(), "arquivo ignorado não vai");
    assert!(text(&b, &["for-each-ref", "refs/hangar"]).is_empty(), "ref privada ficou");
    git::verify(&dest, &export.manifest).unwrap();
}

/// O pacote interrompido deixa a ref sem os objetos dela, e o git do repositório passa a falhar.
#[test]
fn a_ref_left_by_an_interrupted_package_is_removed() {
    let w = World::new();
    let left = w.a.join(".git/refs/hangar/machine-move").join(ID);
    write(&left, format!("{}\n", "1".repeat(40)));
    fails(&w.a, &["for-each-ref", "--format=%(objecttype)", "refs/hangar"]);
    for _ in 0..2 { git::forget_export(&w.a, ID).unwrap(); }
    assert!(text(&w.a, &["for-each-ref", "refs/hangar"]).is_empty() && !left.exists());
}

fn refusal(w: &World, from: &Path) -> &'static str {
    w.export_capped(from, git::MAX_PACKAGE_BYTES).unwrap_err().code
}

/// main com c1 e a branch other com uma mudança que conflita em keep.txt.
fn conflicting(w: &World) {
    sh(&w.a, &["checkout", "-q", "-b", "other"]);
    commit(&w.a, "keep.txt", "other\n", "other");
    sh(&w.a, &["checkout", "-q", "main"]);
    commit(&w.a, "keep.txt", "main\n", "main");
}

#[test]
fn operations_in_progress_refuse() {
    let cases: [(&str, &[&[&str]]); 5] = [
        ("merge", &[&["merge", "-q", "other"]]),
        ("cherry-pick", &[&["cherry-pick", "other"]]),
        ("revert", &[&["revert", "--no-edit", "HEAD~1"]]),
        ("rebase", &[&["checkout", "-q", "other"], &["rebase", "-q", "main"]]),
        ("bisect", &[&["bisect", "start"]]),
    ];
    for (name, steps) in cases {
        let w = World::new();
        conflicting(&w);
        if name == "revert" {
            commit(&w.a, "keep.txt", "main again\n", "again");
        }
        for step in steps {
            let args: Vec<&OsStr> = step.iter().map(OsStr::new).collect();
            raw(&w.a, &args);
        }
        assert_eq!(refusal(&w, &w.a), git::IN_PROGRESS, "{name}");
    }
}

#[test]
fn submodule_lfs_sparse_no_origin_and_empty_refuse() {
    let w = World::new();
    let head = text(&w.a, &["rev-parse", "HEAD"]);
    sh(&w.a, &["update-index", "--add", "--cacheinfo", &format!("160000,{head},sub")]);
    assert_eq!(refusal(&w, &w.a), git::SUBMODULE);

    let w = World::new();
    sh(&w.a, &["init", "-q", "inner"]);
    write(&w.a.join("inner/x.txt"), "x\n");
    configure(&w.a.join("inner"));
    sh(&w.a.join("inner"), &["add", "x.txt"]);
    sh(&w.a.join("inner"), &["commit", "-q", "-m", "inner"]);
    assert_eq!(refusal(&w, &w.a), git::SUBMODULE, "repositório dentro da pasta");

    let w = World::new();
    commit(&w.a, ".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n", "lfs");
    assert_eq!(refusal(&w, &w.a), git::LFS);

    let w = World::new();
    sh(&w.a, &["config", "core.sparseCheckout", "true"]);
    assert_eq!(refusal(&w, &w.a), git::SPARSE);

    let w = World::new();
    sh(&w.a, &["remote", "remove", "origin"]);
    assert_eq!(refusal(&w, &w.a), git::NO_ORIGIN);

    let w = World::new();
    sh(&w.root, &["init", "-q", "-b", "main", "fresh"]);
    let fresh = w.root.join("fresh");
    sh(&fresh, &["remote", "add", "origin", "../origin.git"]);
    assert_eq!(refusal(&w, &fresh), git::EMPTY);
}

/// A com a branch feat (commit local e mudança na pasta) já exportada.
fn feature(w: &World) -> Export {
    sh(&w.a, &["checkout", "-q", "-b", "feat"]);
    commit(&w.a, "local.txt", "local\n", "local");
    write(&w.a.join("keep.txt"), "changed\n");
    write(&w.a.join("new.txt"), "new\n");
    w.export(&w.a)
}

#[test]
fn diverged_branch_refuses_without_effect() {
    let w = World::new();
    let export = feature(&w);
    let b = w.clone("b");
    sh(&b, &["checkout", "-q", "-b", "feat"]);
    commit(&b, "theirs.txt", "theirs\n", "theirs");
    sh(&b, &["checkout", "-q", "main"]);
    let before = repo_state(&b);
    let dest = w.root.join("b-feat");
    let err = import(&b, &export, &dest).unwrap_err();
    assert_eq!(err.code, git::BRANCH_DIVERGED);
    assert!(err.not_undone.is_empty());
    assert!(!dest.exists());
    assert_eq!(repo_state(&b), before);
}

#[test]
fn branch_open_in_another_folder_refuses_even_at_the_same_commit() {
    let w = World::new();
    let export = feature(&w);
    sh(&w.a, &["push", "-q", "origin", "feat"]);
    let b = w.clone("b");
    sh(&b, &["worktree", "add", "-q", "../b-other", "feat"]);
    assert_eq!(text(&b, &["rev-parse", "feat"]), export.manifest.tip);
    let before = repo_state(&b);
    let dest = w.root.join("b-feat");
    let err = import(&b, &export, &dest).unwrap_err();
    assert_eq!(err.code, git::BRANCH_CHECKED_OUT);
    assert!(err.detail.contains("b-other"), "{}", err.detail);
    assert!(!dest.exists());
    assert_eq!(repo_state(&b), before);
}

#[test]
fn undo_leaves_the_repository_as_before() {
    let w = World::new();
    let export = feature(&w);
    let base = text(&w.a, &["rev-parse", "main"]);
    let created = w.clone("b");
    let advanced = w.clone("c");
    sh(&advanced, &["branch", "feat", &base]);
    for (b, change) in [
        (created, BranchChange::Created),
        (advanced, BranchChange::Advanced { from: base.clone() }),
    ] {
        let before = repo_state(&b);
        let dest = b.with_extension("feat");
        let imported = import(&b, &export, &dest).unwrap();
        assert_eq!(imported.change, change);
        assert_eq!(text(&b, &["rev-parse", "feat"]), export.manifest.tip);
        git::undo(&imported).unwrap();
        assert!(!dest.exists());
        assert_eq!(repo_state(&b), before);
        git::undo(&imported).unwrap();
    }
}

#[test]
fn failing_checkout_undoes_and_returns_the_git_error() {
    let w = World::new();
    sh(&w.a, &["config", "core.protectNTFS", "false"]);
    sh(&w.a, &["checkout", "-q", "-b", "feat"]);
    // Nome que o git do destino recusa, como um nome que o Windows não aceita.
    write(&w.a.join("GIT~1/x"), "x\n");
    let export = w.export(&w.a);
    let b = w.clone("b");
    let before = repo_state(&b);
    let dest = w.root.join("b-feat");
    let err = import(&b, &export, &dest).unwrap_err();
    assert_eq!(err.code, git::FAILED, "{}", err.detail);
    assert!(err.detail.contains("invalid path"), "{}", err.detail);
    assert!(err.not_undone.is_empty(), "{:?}", err.not_undone);
    assert!(!dest.exists());
    assert_eq!(repo_state(&b), before);
}

#[test]
fn detached_head_opens_detached_at_the_same_commit() {
    let w = World::new();
    commit(&w.a, "local.txt", "local\n", "local");
    sh(&w.a, &["checkout", "-q", "--detach"]);
    write(&w.a.join("keep.txt"), "changed\n");
    let export = w.export(&w.a);
    assert_eq!(export.manifest.branch, None);
    let b = w.clone("b");
    let dest = w.root.join("b-detached");
    let imported = import(&b, &export, &dest).unwrap();
    assert_eq!(imported.change, BranchChange::Untouched);
    fails(&dest, &["symbolic-ref", "-q", "HEAD"]);
    assert_eq!(text(&dest, &["rev-parse", "HEAD"]), export.manifest.tip);
    assert_eq!(status(&dest), status(&w.a));
}

#[test]
fn source_that_is_a_worktree_exports_its_own_index() {
    let w = World::new();
    sh(&w.a, &["worktree", "add", "-q", "-b", "wt", "../a-wt"]);
    let wt = w.root.join("a-wt");
    commit(&wt, "local.txt", "local\n", "local");
    write(&wt.join("mm.txt"), "staged\n");
    sh(&wt, &["add", "mm.txt"]);
    write(&wt.join("mm.txt"), "unstaged\n");
    write(&wt.join("new.txt"), "new\n");
    let main_before = repo_state(&w.a);
    let export = w.export(&wt);
    assert_eq!(repo_state(&w.a), main_before);
    let b = w.clone("b");
    let dest = w.root.join("b-wt");
    import(&b, &export, &dest).unwrap();
    assert_eq!(status(&dest), status(&wt));
}

#[test]
fn late_destination_fetches_origin() {
    let w = World::new();
    let b = w.clone("b");
    commit(&w.a, "later.txt", "later\n", "later");
    sh(&w.a, &["push", "-q", "origin", "main"]);
    let export = feature(&w);
    let dest = w.root.join("b-feat");
    import(&b, &export, &dest).unwrap();
    assert_eq!(status(&dest), status(&w.a));
}

#[test]
fn shallow_destination_without_the_base_refuses() {
    let w = World::new();
    sh(&w.a, &["checkout", "-q", "-b", "feat"]);
    commit(&w.a, "local.txt", "local\n", "local");
    sh(&w.a, &["checkout", "-q", "main"]);
    commit(&w.a, "later.txt", "later\n", "later");
    sh(&w.a, &["push", "-q", "origin", "main"]);
    sh(&w.a, &["checkout", "-q", "feat"]);
    let export = w.export(&w.a);
    let url = format!("file://{}", w.root.join("origin.git").display());
    sh(&w.root, &["clone", "-q", "--depth", "1", &url, "b"]);
    let b = w.root.join("b");
    let before = repo_state(&b);
    let dest = w.root.join("b-feat");
    let err = import(&b, &export, &dest).unwrap_err();
    assert_eq!(err.code, git::BASE_MISSING);
    assert!(!dest.exists());
    assert_eq!(repo_state(&b), before);
}

fn noise(len: usize, mut seed: u64) -> Vec<u8> {
    (0..len).map(|_| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 56) as u8
    }).collect()
}

#[test]
fn package_over_the_cap_refuses_listing_the_largest_new_files() {
    let w = World::new();
    write(&w.a.join("big1.bin"), noise(30_000, 1));
    write(&w.a.join("dir/big2.bin"), noise(20_000, 2));
    write(&w.a.join("small.txt"), "small\n");
    let refs = text(&w.a, &["for-each-ref"]);
    let err = w.export_capped(&w.a, 10_000).unwrap_err();
    assert_eq!(err.code, git::TOO_BIG);
    let largest: Vec<(&str, u64)> = err.largest.iter().map(|f| (f.path.as_str(), f.bytes)).collect();
    assert_eq!(largest[..2], [("big1.bin", 30_000), ("dir/big2.bin", 20_000)]);
    assert!(!largest.iter().any(|(p, _)| *p == "keep.txt"), "arquivo já publicado não é novo");
    assert!(fs::read_dir(w.root.join("out")).unwrap().next().is_none(), "sobrou arquivo do pacote");
    assert_eq!(text(&w.a, &["for-each-ref"]), refs);
}

#[test]
fn manifest_origin_has_no_credentials() {
    let w = World::new();
    sh(&w.a, &["remote", "set-url", "origin", "https://user:token@host.invalid/r.git"]);
    let export = w.export(&w.a);
    assert_eq!(export.manifest.origin, "https://host.invalid/r.git");
}

#[test]
fn check_refuses_lfs_and_nested_repository_from_the_folder() {
    let w = World::new();
    write(&w.a.join("sub/.gitattributes"), "*.bin filter=lfs diff=lfs merge=lfs -text\n");
    assert_eq!(git::check(&w.a).unwrap_err().code, git::LFS, "gitattributes novo na pasta");

    let w = World::new();
    write(&w.a.join(".git/info/attributes"), "*.bin filter=lfs\n");
    assert_eq!(git::check(&w.a).unwrap_err().code, git::LFS, "info/attributes");

    let w = World::new();
    sh(&w.a, &["init", "-q", "new/inner"]);
    assert_eq!(git::check(&w.a).unwrap_err().code, git::SUBMODULE);
}

#[test]
fn origin_never_fetched_refuses() {
    let w = World::new();
    sh(&w.root, &["init", "-q", "-b", "main", "fresh"]);
    let fresh = w.root.join("fresh");
    configure(&fresh);
    commit(&fresh, "x.txt", "x\n", "x");
    sh(&fresh, &["remote", "add", "origin", "../origin.git"]);
    let err = git::check(&fresh).unwrap_err();
    assert_eq!(err.code, git::NO_ORIGIN);
    assert!(err.detail.contains("nunca buscado"), "{}", err.detail);
}

/// Os retratos (índice e pasta) vão só no pacote: o .git da origem não ganha objeto nenhum.
#[test]
fn export_writes_no_object_into_the_origin() {
    let w = World::new();
    write(&w.a.join("novo.txt"), "novo\n");
    let export = w.export(&w.a);
    for object in [&export.manifest.worktree, &export.manifest.index] {
        let found = Command::new("git").arg("-C").arg(&w.a).args(["cat-file", "-e", object]).status().unwrap();
        assert!(!found.success(), "{object} ficou no .git da origem");
    }
}

/// O arquivo novo desmarcado fica na origem, não chega lá e não pesa; o que se parece com ele vai.
#[test]
fn new_files_left_behind_stay_here_and_do_not_travel() {
    let w = World::new();
    write(&w.a.join("videos/filme.mp4"), noise(200_000, 3));
    write(&w.a.join("nota [1].txt"), "fica\n");
    write(&w.a.join("nota 1.txt"), "vai\n");
    write(&w.a.join("keep.txt"), "mudou\n");
    assert_eq!(hangar_machine_move::extra::fresh(&w.a), (vec![("videos/".to_owned(), 200_000), ("nota [1].txt".to_owned(), 5), ("nota 1.txt".to_owned(), 4)], 3));
    let out = w.root.join("out");
    let export = git::export(&w.a, ID, &out, 100_000, &["videos/".to_owned(), "nota [1].txt".to_owned()]).unwrap();
    let b = w.clone("b");
    sh(&b, &["checkout", "-q", "--detach"]);
    let dest = w.root.join("b-main");
    import(&b, &export, &dest).unwrap();
    assert!(!dest.join("videos").exists() && !dest.join("nota [1].txt").exists());
    assert_eq!(fs::read_to_string(dest.join("nota 1.txt")).unwrap(), "vai\n");
    assert_eq!(fs::read_to_string(dest.join("keep.txt")).unwrap(), "mudou\n");
    assert!(w.a.join("videos/filme.mp4").is_file(), "a origem fica como estava");
}

/// O que só uma regra da outra máquina ignorava não aparece como arquivo novo na pasta que chegou.
#[test]
fn what_only_the_other_machine_ignored_stays_ignored_here() {
    let w = World::new();
    write(&w.a.join(".gitignore"), "*.log\n");
    let items = ["planos/".to_owned(), ".env".to_owned(), "nota [1].txt".to_owned(), "logs/".to_owned()];
    let files = ["planos/fundo/a.md", ".env", "nota [1].txt", "logs/a.log"]
        .map(|path| hangar_machine_move::extra::ExtraFile { path: path.into(), bytes: 1, mode: None, link: None });
    let exclude = w.a.join(".git/info/exclude");
    fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    // Regra antiga em Latin-1, sem quebra no fim.
    fs::write(&exclude, b"/caf\xe9").unwrap();
    for _ in 0..2 { git::ignore_here(&w.a, &items, &files).unwrap(); }
    for file in &files { write(&w.a.join(&file.path), "x"); }
    write(&w.a.join("nota 1.txt"), "x");
    assert_eq!(text(&w.a, &["ls-files", "--others", "--exclude-standard"]), "nota 1.txt");
    let raw = fs::read(&exclude).unwrap();
    let rules = String::from_utf8_lossy(&raw);
    assert!(raw.starts_with(b"/caf\xe9\n"), "{rules}");
    assert_eq!((rules.matches("/.env").count(), rules.contains("/logs/")), (1, false), "{rules}");
}

/// Desmarcar um item só abre o espaço do que sai mesmo do pacote.
#[test]
fn a_new_item_weighs_only_what_leaves_the_package_with_it() {
    let w = World::new();
    let known = fs::read_to_string(w.a.join("keep.txt")).unwrap();
    for (path, content) in [("a/igual.txt", "o mesmo conteudo"), ("b/igual.txt", "o mesmo conteudo"), ("c/copia.txt", known.as_str()), ("d/novo.txt", "so aqui")] { write(&w.a.join(path), content); }
    let items = ["a/", "b/", "c/", "d/"].map(str::to_owned);
    let (_, weights) = git::export_weighed(&w.a, ID, &w.root.join("out"), &items).unwrap();
    assert_eq!(items.each_ref().map(|item| weights[item] > 0), [false, false, false, true], "{weights:?}");
}

/// A pasta que fica com os arquivos desmarcados não segura a branch, e nada nela muda.
#[test]
fn a_folder_left_behind_lets_go_of_the_branch() {
    let w = World::new();
    write(&w.a.join("keep.txt"), "mudou\n");
    write(&w.a.join("novo.txt"), "novo\n");
    let (tip, status) = (text(&w.a, &["rev-parse", "HEAD"]), text(&w.a, &["status", "--porcelain"]));
    git::detach(&w.a).unwrap();
    assert_eq!(git::branch_of(&w.a).unwrap(), None);
    assert_eq!((text(&w.a, &["rev-parse", "HEAD"]), text(&w.a, &["status", "--porcelain"])), (tip, status));
}

/// A pasta do pacote nasce no export: nenhum chamador precisa lembrar de criá-la.
#[test]
fn export_makes_its_own_package_folder() {
    let w = World::new();
    let out = w.root.join("novo").join("pacote");
    let export = git::export(&w.a, ID, &out, git::MAX_PACKAGE_BYTES, &[]).unwrap();
    assert!(export.bundle.starts_with(&out) && export.bundle.is_file());
}

#[test]
fn relative_paths_refuse() {
    let w = World::new();
    assert_eq!(git::export(&w.a, ID, Path::new("out"), git::MAX_PACKAGE_BYTES, &[]).unwrap_err().code, git::INVALID);
    let export = feature(&w);
    let b = w.clone("b");
    let err = git::import(&b, Path::new("t2move.bundle"), &export.manifest, &w.root.join("b-feat"), &mut |_| Ok(()));
    assert_eq!(err.unwrap_err().code, git::INVALID);
}

#[test]
fn repeated_export_with_the_same_id_clears_leftovers() {
    let w = World::new();
    let head = text(&w.a, &["rev-parse", "HEAD"]);
    sh(&w.a, &["update-ref", &format!("refs/hangar/machine-move/{ID}"), &head]);
    write(&w.root.join(format!("out/{ID}.index")), "lixo");
    write(&w.root.join(format!("out/{ID}.bundle")), "lixo");
    let export = feature(&w);
    assert!(text(&w.a, &["for-each-ref", "refs/hangar"]).is_empty());
    let names: Vec<_> = fs::read_dir(w.root.join("out")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, [OsStr::new("t2move.bundle")]);
    let b = w.clone("b");
    import(&b, &export, &w.root.join("b-feat")).unwrap();
}

/// Cabeçalho do bundle v2: pré-requisitos ("-<sha>") e refs ("<sha> <ref>").
fn bundle_header(path: &Path) -> (Vec<String>, Vec<String>) {
    let bytes = fs::read(path).unwrap();
    let end = bytes.windows(2).position(|w| w == b"\n\n").unwrap();
    let header = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let mut lines = header.lines().skip(1);
    let (mut prereqs, mut refs) = (Vec::new(), Vec::new());
    for line in lines.by_ref() {
        match line.strip_prefix('-') {
            Some(p) => prereqs.push(p.split(' ').next().unwrap().to_owned()),
            None => refs.push(line.split_once(' ').unwrap().1.to_owned()),
        }
    }
    (prereqs, refs)
}

#[test]
fn published_commits_stay_out_of_the_bundle() {
    let w = World::new();
    let base = text(&w.a, &["rev-parse", "HEAD"]);
    let export = feature(&w);
    let (prereqs, refs) = bundle_header(&export.bundle);
    assert_eq!(prereqs, [base], "o commit publicado é pré-requisito, não conteúdo");
    assert_eq!(refs, [format!("refs/hangar/machine-move/{ID}")]);
}

#[test]
fn undo_reports_a_branch_that_moved_after_the_import() {
    let w = World::new();
    let export = feature(&w);
    let base = text(&w.a, &["rev-parse", "main"]);
    let b = w.clone("b");
    let dest = w.root.join("b-feat");
    let imported = import(&b, &export, &dest).unwrap();
    sh(&b, &["update-ref", "refs/heads/feat", &base]);
    let err = git::undo(&imported).unwrap_err();
    assert_eq!(err.code, git::UNDO_INCOMPLETE);
    assert_eq!(err.not_undone.len(), 1, "{:?}", err.not_undone);
    assert!(err.not_undone[0].starts_with("branch feat"), "{:?}", err.not_undone);
    assert!(!dest.exists(), "a worktree sai mesmo assim");
    assert_eq!(text(&b, &["rev-parse", "feat"]), base, "a branch movida por outro fica");
}

#[test]
fn invalid_manifest_refuses_without_effect() {
    let w = World::new();
    let export = feature(&w);
    let b = w.clone("b");
    let before = repo_state(&b);
    let dest = w.root.join("b-feat");
    let mut cases = Vec::new();
    for id in ["../x", "", "a/b"] {
        let mut m = export.manifest.clone();
        m.id = id.to_owned();
        cases.push((m, git::INVALID));
    }
    for branch in ["-x", "a..b", "bad name"] {
        let mut m = export.manifest.clone();
        m.branch = Some(branch.to_owned());
        cases.push((m, git::INVALID));
    }
    for (manifest, code) in cases {
        let err = git::import(&b, &export.bundle, &manifest, &dest, &mut |_| Ok(())).unwrap_err();
        assert_eq!(err.code, code, "{manifest:?}");
        assert!(!dest.exists());
        assert_eq!(repo_state(&b), before);
    }
}

#[test]
fn effect_hook_runs_before_each_effect_and_its_failure_aborts() {
    let w = World::new();
    let export = feature(&w);
    let b = w.clone("b");
    let dest = w.root.join("b-feat");
    // Em cada chamada, o efeito anunciado ainda não aconteceu.
    let mut seen = Vec::new();
    import_with(&b, &export, &dest, &mut |partial| {
        let in_ref = !text(&b, &["for-each-ref", "refs/hangar"]).is_empty();
        let branch = !text(&b, &["for-each-ref", "refs/heads/feat"]).is_empty();
        seen.push((partial.change.clone(), in_ref, branch, partial.dest.exists()));
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, [
        (BranchChange::Untouched, false, false, false),
        (BranchChange::Created, true, false, false),
        (BranchChange::Created, true, true, false),
    ]);

    let c = w.clone("c");
    let before = repo_state(&c);
    let dest = w.root.join("c-feat");
    let mut calls = 0;
    let err = import_with(&c, &export, &dest, &mut |_| {
        calls += 1;
        if calls == 2 { Err(git::GitError::new(git::FAILED, "registro não gravou")) } else { Ok(()) }
    })
    .unwrap_err();
    assert_eq!(err.detail, "registro não gravou");
    assert!(!dest.exists());
    assert_eq!(repo_state(&c), before, "a branch não nasce e a ref privada sai");
}

#[test]
fn only_what_no_commit_has_is_new_in_the_stage() {
    isolate();
    let dir = tempfile::tempdir().unwrap();
    sh(dir.path(), &["init", "-q"]);
    configure(dir.path());
    commit(dir.path(), "a.rs", "um", "um");
    for (file, content) in [("a.rs", "dois"), (".env.local", "A=1"), ("loose.rs", "")] { write(&dir.path().join(file), content); }
    sh(dir.path(), &["add", "--", "a.rs", ".env.local"]);
    assert_eq!(git::staged_new(dir.path()).unwrap(), [".env.local"]);
}

fn import_with(b: &Path, export: &Export, dest: &Path, hook: git::OnEffect) -> Result<git::Imported, git::GitError> {
    git::import(b, &export.bundle, &export.manifest, dest, hook)
}
