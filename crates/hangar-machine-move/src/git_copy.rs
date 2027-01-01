//! Cópia de um repositório que recebe retrato atrás de retrato (`export_from`) sem recompilar o que não mudou: o índice
//! dela fica igual aos arquivos, e o git só regrava o que mudou de conteúdo.
use std::{fs, path::Path};

use crate::git::{FAILED, GitManifest, Result, VERIFY_FAILED, fail, git, git_ok, in_ref, ok, out_ref, resolve, run, validate};

/// O último retrato aplicado: com ele, o próximo pacote leva só a diferença.
const LAST: &str = "refs/hangar/copy/last";
/// Commits oferecidos a quem monta o pacote, dos mais novos para os mais velhos.
const TIPS: &str = "--count=200";

/// Cria `dest` a partir de `source`, um repositório desta máquina, com o `origin` de verdade.
pub fn create(source: &Path, dest: &Path) -> Result<()> {
    let origin = git_ok(source, &["remote", "get-url", "origin"])?;
    let parent = dest.parent().ok_or_else(|| fail(FAILED, "a cópia precisa de uma pasta"))?;
    let name = dest.file_name().ok_or_else(|| fail(FAILED, "a cópia precisa de um nome"))?.to_string_lossy();
    fs::create_dir_all(parent).map_err(|e| fail(FAILED, format!("criar a pasta das cópias: {e}")))?;
    let temp = parent.join(format!(".{name}.new"));
    // Sobra de uma criação interrompida; quem chama segura a trava da cópia.
    if temp.exists() { hangar_core::fs::remove_tree(&temp).map_err(|e| fail(FAILED, format!("apagar a sobra da cópia: {e}")))?; }
    ok(git(source).args(["clone", "--quiet", "--no-checkout", "--no-tags", "--"]).arg(source).arg(&temp))?;
    git_ok(&temp, &["remote", "set-url", "origin", &origin])?;
    refresh(source, &temp)?;
    fs::rename(&temp, dest).map_err(|e| fail(FAILED, format!("publicar a cópia: {e}")))
}

/// Traz para a cópia o que `source` já buscou do origin, sem rede.
pub fn refresh(source: &Path, copy: &Path) -> Result<()> {
    ok(git(copy).args(["fetch", "--quiet", "--no-tags", "--prune", "--no-write-fetch-head", "--"]).arg(source)
        .arg("+refs/remotes/origin/*:refs/remotes/origin/*")).map(drop)
}

/// Os commits que a cópia tem, para o `export_from` da origem.
pub fn tips(copy: &Path) -> Result<Vec<String>> {
    let list = git_ok(copy, &["for-each-ref", "--sort=-committerdate", TIPS, "--format=%(objectname)", "refs/remotes/origin", LAST])?;
    let mut seen = std::collections::HashSet::new();
    Ok(list.lines().filter(|sha| seen.insert(*sha)).map(str::to_owned).collect())
}

/// O que sobra na cópia além do retrato.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leftovers {
    /// Mesmo checkout: os ignorados ficam.
    KeepIgnored,
    /// Outro checkout: os ignorados saem, menos o `target`, para um arquivo de lá não fazer passar o que aqui falharia.
    KeepBuild,
    /// O que já estava compilado não serve.
    Nothing,
}

/// Leva a cópia ao retrato `manifest`: HEAD no commit da origem, pasta e índice nos arquivos dela.
pub fn apply(copy: &Path, bundle: &Path, manifest: &GitManifest, leftovers: Leftovers) -> Result<()> {
    validate(copy, manifest)?;
    let reference = in_ref(&manifest.id);
    ok(git(copy).args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--"]).arg(bundle)
        .arg(format!("+{}:{reference}", out_ref(&manifest.id))))?;
    let chain = [(reference.clone(), &manifest.worktree), (format!("{reference}^1"), &manifest.index), (format!("{reference}^1^1"), &manifest.tip)];
    for (rev, want) in chain {
        if resolve(copy, &format!("{rev}^{{commit}}"))?.as_deref() != Some(want.as_str()) {
            return Err(fail(VERIFY_FAILED, format!("o pacote não traz a cadeia esperada ({rev})")));
        }
    }
    // Um git que caiu no meio deixa a trava do índice; a cópia é de um comando por vez.
    let lock = copy.join(".git").join("index.lock");
    if lock.exists() { fs::remove_file(&lock).map_err(|e| fail(FAILED, format!("soltar o índice da cópia: {e}")))?; }
    let reset = run(git(copy).args(["reset", "--hard", "--quiet", &manifest.worktree]))?;
    if reset.code != 0 || reset.stderr.lines().any(|line| line.starts_with("error:")) {
        return Err(fail(FAILED, hangar_workspace::git::scrub(&reset.reason("git reset falhou"))));
    }
    let clean: &[&str] = match leftovers {
        Leftovers::KeepIgnored => &["clean", "-ffdq"],
        Leftovers::KeepBuild => &["clean", "-ffdxq", "-e", "target"],
        Leftovers::Nothing => &["clean", "-ffdxq"],
    };
    git_ok(copy, clean)?;
    // Só o HEAD muda: o índice fica nos arquivos, com as datas que evitam regravar tudo na próxima vez.
    git_ok(copy, &["update-ref", "--no-deref", "HEAD", &manifest.tip])?;
    git_ok(copy, &["update-ref", LAST, &manifest.worktree])?;
    git_ok(copy, &["update-ref", "-d", &reference])?;
    let tree = git_ok(copy, &["rev-parse", &format!("{}^{{tree}}", manifest.worktree)])?;
    if git_ok(copy, &["write-tree"])? != tree || run(git(copy).args(["diff-files", "--quiet"]))?.code != 0 {
        return Err(fail(VERIFY_FAILED, "os arquivos da cópia diferem dos da origem"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::git::{BASE_MISSING, export_from};

    const LIMIT: u64 = 100 * 1024 * 1024;

    fn sh(cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git").arg("-C").arg(cwd)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn modified(path: &Path) -> SystemTime { fs::metadata(path).unwrap().modified().unwrap() }

    struct Case { dir: tempfile::TempDir }

    impl Case {
        /// `work` é o checkout da origem; `there`, o repositório que a outra máquina já tem.
        fn new() -> Self {
            let case = Self { dir: tempfile::tempdir().unwrap() };
            let seed = case.at("seed");
            fs::create_dir_all(&seed).unwrap();
            sh(&seed, &["init", "-q", "-b", "main"]);
            for (name, text) in [("same.rs", "igual"), ("edited.rs", "antes"), ("gone.rs", "sai"), (".gitignore", "target\n.env\ncache\n")] {
                fs::write(seed.join(name), text).unwrap();
            }
            sh(&seed, &["add", "."]);
            sh(&seed, &["commit", "-qm", "base"]);
            sh(case.dir.path(), &["clone", "-q", "--bare", "seed", "origin.git"]);
            for name in ["work", "there"] { sh(case.dir.path(), &["clone", "-q", "origin.git", name]); }
            create(&case.at("there"), &case.at("copies/app")).unwrap();
            case
        }

        fn at(&self, name: &str) -> PathBuf { self.dir.path().join(name) }

        fn send(&self, id: &str, leftovers: Leftovers) {
            let copy = self.at("copies/app");
            let export = export_from(&self.at("work"), id, &self.at("out"), LIMIT, &[], &tips(&copy).unwrap()).unwrap();
            apply(&copy, &export.bundle, &export.manifest, leftovers).unwrap();
        }
    }

    #[test]
    fn only_what_changed_is_rewritten_and_the_build_stays() {
        let case = Case::new();
        let (work, copy) = (case.at("work"), case.at("copies/app"));
        case.send("um", Leftovers::KeepBuild);
        assert_eq!(sh(&copy, &["remote", "get-url", "origin"]), sh(&case.at("there"), &["remote", "get-url", "origin"]));
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for name in ["same.rs", "edited.rs"] {
            fs::File::options().write(true).open(copy.join(name)).unwrap().set_modified(old).unwrap();
        }
        // O estado de uma cópia parada: o índice já conhece a data dos arquivos.
        sh(&copy, &["update-index", "-q", "--refresh"]);
        for folder in ["target", "cache"] {
            fs::create_dir_all(copy.join(folder)).unwrap();
            fs::write(copy.join(folder).join("x"), "x").unwrap();
        }
        fs::write(work.join("edited.rs"), "depois").unwrap();
        fs::remove_file(work.join("gone.rs")).unwrap();
        fs::write(work.join("new.rs"), "novo").unwrap();
        fs::write(work.join(".env"), "segredo").unwrap();
        let status = sh(&work, &["status", "--porcelain"]);
        case.send("dois", Leftovers::KeepIgnored);
        assert_eq!(modified(&copy.join("same.rs")), old);
        assert_ne!(modified(&copy.join("edited.rs")), old);
        assert_eq!(fs::read_to_string(copy.join("edited.rs")).unwrap(), "depois");
        assert!(copy.join("new.rs").exists() && !copy.join("gone.rs").exists() && !copy.join(".env").exists());
        assert!(copy.join("target/x").exists() && copy.join("cache/x").exists());
        assert_eq!(sh(&copy, &["rev-parse", "HEAD"]), sh(&work, &["rev-parse", "HEAD"]));
        assert_eq!(sh(&work, &["status", "--porcelain"]), status, "a origem não muda");

        case.send("tres", Leftovers::KeepBuild);
        assert!(copy.join("target/x").exists() && !copy.join("cache/x").exists());
        case.send("quatro", Leftovers::Nothing);
        assert!(!copy.join("target").exists());
    }

    #[test]
    fn commit_published_only_here_travels_and_a_stranger_repository_is_refused() {
        let case = Case::new();
        let work = case.at("work");
        fs::write(work.join("edited.rs"), "publicado depois").unwrap();
        sh(&work, &["commit", "-qam", "novo"]);
        // Já está no origin da origem, mas a outra máquina ainda não buscou.
        sh(&work, &["push", "-q", "origin", "main"]);
        case.send("um", Leftovers::KeepBuild);
        assert_eq!(sh(&case.at("copies/app"), &["rev-parse", "HEAD"]), sh(&work, &["rev-parse", "HEAD"]));
        let refused = export_from(&work, "dois", &case.at("out"), LIMIT, &[], &["a".repeat(40)]).unwrap_err();
        assert_eq!(refused.code, BASE_MISSING);
    }
}
