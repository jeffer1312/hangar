//! Cópia de um repositório que recebe retrato atrás de retrato (`export_from`) sem recompilar o que não mudou: o índice
//! dela fica igual aos arquivos, e o git só regrava o que mudou de conteúdo.
use std::{fs, path::Path};

use crate::git::{ALTERED, FAILED, GitManifest, Result, VERIFY_FAILED, check_chain, disk_digest, fail, git, git_ok, in_ref, ok, out_ref, paths, run, validate};

/// O commit da origem no último pacote, que ela ainda tem: o próximo não leva de novo os que não foram publicados.
const LAST: &str = "refs/hangar/copy/last";
/// Oferecidos a quem monta o pacote: pontas de branch e commits recentes, porque a origem pode estar atrasada.
const TIPS: &str = "--count=200";
const RECENT: &str = "--max-count=1000";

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
    let recent = git_ok(copy, &["rev-list", RECENT, "--remotes=origin"])?;
    let mut seen = std::collections::HashSet::new();
    Ok(list.lines().chain(recent.lines()).filter(|sha| seen.insert(*sha)).map(str::to_owned).collect())
}

/// Leva a cópia ao retrato `manifest`: HEAD no commit da origem, pasta e índice nos arquivos dela. Do que o git ignora, só
/// fica o que tem um destes nomes (`keep`). `disk`: o que a origem leu dos arquivos dela, byte a byte.
pub fn apply(copy: &Path, bundle: &Path, manifest: &GitManifest, disk: &str, keep: &[&str]) -> Result<()> {
    validate(copy, manifest)?;
    let reference = in_ref(&manifest.id);
    ok(git(copy).args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--"]).arg(bundle)
        .arg(format!("+{}:{reference}", out_ref(&manifest.id))))?;
    check_chain(copy, &reference, manifest)?;
    // Um git que caiu no meio deixa a trava do índice; a cópia é de um comando por vez.
    let lock = copy.join(".git").join("index.lock");
    if lock.exists() { fs::remove_file(&lock).map_err(|e| fail(FAILED, format!("soltar o índice da cópia: {e}")))?; }
    let reset = run(git(copy).args(["reset", "--hard", "--quiet", &manifest.worktree]))?;
    if reset.code != 0 || reset.stderr.lines().any(|line| line.starts_with("error:")) {
        return Err(fail(FAILED, hangar_workspace::git::scrub(&reset.reason("git reset falhou"))));
    }
    let mut clean = git(copy);
    clean.args(["clean", "-ffdqx"]);
    for name in keep { clean.args(["-e", name]); }
    ok(&mut clean)?;
    // Só o HEAD muda: o índice fica nos arquivos, com as datas que evitam regravar tudo na próxima vez.
    git_ok(copy, &["update-ref", "--no-deref", "HEAD", &manifest.tip])?;
    git_ok(copy, &["update-ref", LAST, &manifest.tip])?;
    git_ok(copy, &["update-ref", "-d", &reference])?;
    let tree = git_ok(copy, &["rev-parse", &format!("{}^{{tree}}", manifest.worktree)])?;
    if git_ok(copy, &["write-tree"])? != tree || run(git(copy).args(["diff-files", "--quiet"]))?.code != 0 {
        return Err(fail(VERIFY_FAILED, "os arquivos da cópia diferem dos da origem"));
    }
    if disk_digest(copy, &|| git(copy))? != disk {
        // O índice diria que eles estão em dia: sem ele, a próxima vez regrava todos.
        fs::remove_file(copy.join(".git").join("index")).map_err(|e| fail(FAILED, format!("apagar o índice da cópia: {e}")))?;
        return Err(fail(ALTERED, "os arquivos no disco não são os que o git guarda: filtro, quebra de linha, permissão, link ou arquivo que ele foi mandado não olhar"));
    }
    Ok(())
}

/// Os arquivos do índice que têm outro conteúdo no disco, ou que saíram dele. Sem o `--refresh`, o que só foi tocado apareceria.
pub fn changed(copy: &Path) -> Result<Vec<String>> {
    git_ok(copy, &["update-index", "-q", "--refresh"])?;
    paths(copy, &["diff-files", "--name-only", "-z"])
}

// Só o Linux manda e recebe comandos; no Windows, o git do sistema converte a quebra de linha de um lado só.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::git::{BASE_MISSING, export_from};

    const BUILD: &[&str] = &["target"];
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

        /// Os arquivos novos que foram.
        fn send(&self, id: &str, keep: &[&str]) -> Vec<String> {
            let copy = self.at("copies/app");
            let (export, sent) = export_from(&self.at("work"), id, &self.at("out"), LIMIT, &[], &tips(&copy).unwrap()).unwrap();
            apply(&copy, &export.bundle, &export.manifest, &sent.disk, keep).unwrap();
            sent.added
        }
    }

    #[test]
    fn only_what_changed_is_rewritten_and_the_build_stays() {
        let case = Case::new();
        let (work, copy) = (case.at("work"), case.at("copies/app"));
        case.send("um", BUILD);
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
        assert_eq!(case.send("dois", BUILD), ["new.rs"]);
        assert_eq!(modified(&copy.join("same.rs")), old);
        assert_ne!(modified(&copy.join("edited.rs")), old);
        assert_eq!(fs::read_to_string(copy.join("edited.rs")).unwrap(), "depois");
        assert!(copy.join("new.rs").exists() && !copy.join("gone.rs").exists() && !copy.join(".env").exists());
        assert!(copy.join("target/x").exists() && !copy.join("cache/x").exists());
        assert_eq!(sh(&copy, &["rev-parse", "HEAD"]), sh(&work, &["rev-parse", "HEAD"]));
        assert_eq!(sh(&work, &["status", "--porcelain"]), status, "a origem não muda");
    }

    #[test]
    fn a_file_staged_and_then_removed_still_counts_as_new() {
        let case = Case::new();
        let work = case.at("work");
        fs::write(work.join("a.key"), "segredo").unwrap();
        sh(&work, &["add", "a.key"]);
        fs::remove_file(work.join("a.key")).unwrap();
        assert_eq!(case.send("um", BUILD), ["a.key"]);
    }

    #[test]
    fn bytes_that_git_hides_are_refused_and_the_copy_recovers() {
        let case = Case::new();
        let (work, copy) = (case.at("work"), case.at("copies/app"));
        let once = |id: &str| {
            let (export, sent) = export_from(&work, id, &case.at("out"), LIMIT, &[], &tips(&copy).unwrap()).unwrap();
            apply(&copy, &export.bundle, &export.manifest, &sent.disk, BUILD).map_err(|error| error.code)
        };
        fs::write(work.join(".gitattributes"), "*.cmd text eol=crlf\n").unwrap();
        fs::write(work.join("run.cmd"), "um\r\n").unwrap();
        fs::write(work.join("new.rs"), "um\r\ndois\r\n").unwrap();
        assert_eq!(once("conversao-igual"), Ok(()));
        fs::write(work.join("run.cmd"), "um\n").unwrap();
        assert_eq!(once("quebra-so-la"), Err(ALTERED));
        fs::write(work.join("run.cmd"), "um\r\n").unwrap();
        sh(&work, &["config", "core.autocrlf", "input"]);
        assert_eq!(once("quebra-so-aqui"), Err(ALTERED));
        sh(&work, &["config", "--unset", "core.autocrlf"]);
        sh(&work, &["update-index", "--assume-unchanged", "same.rs"]);
        fs::write(work.join("same.rs"), "outro").unwrap();
        assert_eq!(once("nao-olha"), Err(ALTERED));
        sh(&work, &["update-index", "--no-assume-unchanged", "same.rs"]);
        // O nome entre aspas não pode ser lido como o do arquivo sem elas.
        fs::write(work.join("\"new.rs\""), "um\r\n").unwrap();
        fs::write(work.join("duas\nlinhas"), "um\n").unwrap();
        std::os::unix::fs::symlink("same.rs", work.join("link")).unwrap();
        sh(&work, &["add", "link"]);
        assert_eq!(once("nomes-e-link"), Ok(()));
        sh(&work, &["config", "core.autocrlf", "input"]);
        fs::write(work.join("new.rs"), "um\n").unwrap();
        assert_eq!(once("nome-entre-aspas"), Err(ALTERED));
        sh(&work, &["config", "--unset", "core.autocrlf"]);
        sh(&work, &["config", "core.symlinks", "false"]);
        fs::remove_file(work.join("link")).unwrap();
        fs::write(work.join("link"), "same.rs").unwrap();
        assert_eq!(once("link-vira-arquivo"), Err(ALTERED));
        sh(&work, &["config", "--unset", "core.symlinks"]);
        fs::remove_file(work.join("link")).unwrap();
        sh(&work, &["config", "core.fileMode", "false"]);
        fs::set_permissions(work.join("same.rs"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(once("programa-so-aqui"), Err(ALTERED));
        sh(&work, &["config", "core.fileMode", "true"]);
        fs::write(copy.join(".git/info/attributes"), "*.rs filter=x\n").unwrap();
        sh(&copy, &["config", "filter.x.smudge", "tr a-z A-Z"]);
        sh(&copy, &["config", "filter.x.clean", "tr A-Z a-z"]);
        assert_eq!(once("filtro"), Err(ALTERED));
        fs::remove_file(copy.join(".git/info/attributes")).unwrap();
        assert_eq!(once("voltou"), Ok(()));
        assert_eq!(fs::read_to_string(copy.join("same.rs")).unwrap(), "outro");
    }

    #[test]
    fn an_origin_that_has_not_fetched_yet_still_sends() {
        let case = Case::new();
        sh(case.dir.path(), &["clone", "-q", "origin.git", "other"]);
        let other = case.at("other");
        fs::write(other.join("new.rs"), "novo").unwrap();
        sh(&other, &["add", "new.rs"]);
        sh(&other, &["commit", "-qm", "novo"]);
        sh(&other, &["push", "-q", "origin", "main"]);
        sh(&case.at("there"), &["fetch", "-q"]);
        refresh(&case.at("there"), &case.at("copies/app")).unwrap();
        case.send("um", BUILD);
        assert!(!case.at("copies/app/new.rs").exists());
    }

    #[test]
    fn commit_published_only_here_travels_and_a_stranger_repository_is_refused() {
        let case = Case::new();
        let work = case.at("work");
        fs::write(work.join("edited.rs"), "publicado depois").unwrap();
        sh(&work, &["commit", "-qam", "novo"]);
        // Já está no origin da origem, mas a outra máquina ainda não buscou.
        sh(&work, &["push", "-q", "origin", "main"]);
        case.send("um", BUILD);
        assert_eq!(sh(&case.at("copies/app"), &["rev-parse", "HEAD"]), sh(&work, &["rev-parse", "HEAD"]));
        // Commit sem push também só viaja uma vez.
        fs::write(work.join("edited.rs"), "sem push").unwrap();
        sh(&work, &["commit", "-qam", "local"]);
        case.send("tres", BUILD);
        assert!(tips(&case.at("copies/app")).unwrap().contains(&sh(&work, &["rev-parse", "HEAD"])));
        let refused = export_from(&work, "dois", &case.at("out"), LIMIT, &[], &["a".repeat(40)]).unwrap_err();
        assert_eq!(refused.code, BASE_MISSING);
    }
}
