//! O código por lista de arquivos: o que está no disco do checkout, com o resumo de cada um. Serve ao projeto que não cabe no
//! pacote do git: com submódulo, sem `origin`, ou que a outra máquina não tem.
use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use hangar_machine_move::archive::Sha256;
use hangar_machine_move::git::{self, GitError};
use serde::{Deserialize, Serialize};

/// As posições que faltam cabem numa resposta entre máquinas até aqui.
const MAX_FILES: usize = 100_000;
/// Mexido há menos que isto, o arquivo ainda pode mudar sem a data dele mudar.
const QUIET_SECS: i64 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    /// O SHA-256.
    File(String),
    /// Um arquivo com o bit de execução.
    Program(String),
    /// Para onde aponta.
    Link(String),
}

/// Pelo caminho, com `/` e relativo à raiz. A ordem é a mesma nas duas máquinas, e a posição diz qual é o arquivo.
pub type Files = BTreeMap<String, Content>;

/// Os de `positions`; posição que a lista não tem fica de fora.
pub fn at<'a>(files: &'a Files, positions: &[u32]) -> Vec<(u32, &'a str, &'a Content)> {
    let all: Vec<_> = files.iter().collect();
    positions.iter().filter_map(|at| all.get(*at as usize).map(|(path, content)| (*at, path.as_str(), *content))).collect()
}

/// As pastas acima do caminho, da mais de fora para dentro.
pub(crate) fn folders_of(path: &str) -> impl Iterator<Item = &str> { path.match_indices('/').map(|(at, _)| &path[..at]) }

/// Nenhum caminho sai da pasta, entra num `.git` ou passa por dentro de outro da lista, e nenhum link aponta para fora.
/// Conferido na origem e de novo em quem recebe.
pub fn check(files: &Files) -> Result<(), String> {
    if files.len() > MAX_FILES { return Err(format!("o projeto tem mais de {MAX_FILES} arquivos")); }
    for (path, content) in files {
        let plain = !path.contains('\0') && path.split('/').all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"));
        if !plain || folders_of(path).any(|folder| files.contains_key(folder)) { return Err(format!("{path:?} não é um caminho de dentro do projeto")); }
        match content {
            Content::Link(to) if !stays(path, to) => return Err(format!("o link {path} aponta para fora do projeto")),
            Content::File(sha) | Content::Program(sha) if sha.len() != 64 => return Err(format!("{path} veio sem resumo")),
            _ => {}
        }
    }
    Ok(())
}

/// O destino do link continua na pasta, e não é um `.git`, que não vai. `..` só no começo: depois de um nome, que pode ser outro link, ele subiria de outro lugar.
fn stays(path: &str, to: &str) -> bool {
    let (mut above, mut named) = (folders_of(path).count(), false);
    !to.is_empty() && !to.starts_with('/') && !to.contains('\0') && to.split('/').all(|part| match part {
        "" | "." => true,
        ".." if named || above == 0 => false,
        ".." => { above -= 1; true }
        name => { named = true; !name.eq_ignore_ascii_case(".git") }
    })
}

#[derive(Debug)]
pub struct Snapshot {
    pub files: Files,
    /// Os novos que ficaram por parecer segredo.
    pub left: Vec<String>,
}

/// A leitura do git troca `\r` por quebra de linha e o que não é texto por `U+FFFD`: o nome lido não é o do arquivo, e ele ficaria
/// para trás, ou escaparia de uma exclusão, sem ninguém saber.
pub fn exact_name(path: &str) -> Result<(), GitError> {
    if !path.contains(['\n', '\u{FFFD}']) { return Ok(()); }
    Err(GitError::new("remote_run_name", format!("o nome de um arquivo não é texto comum: {path:?}")))
}

/// O que o checkout tem no disco agora. `secret`: o arquivo que nenhum commit tem e não sai daqui.
pub fn snapshot(root: &Path, seen: &mut Seen, now: SystemTime, secret: impl Fn(&str) -> bool) -> Result<Snapshot, GitError> {
    let (mut files, mut left) = (Files::new(), Vec::new());
    for (path, new) in git::tree(root)?.files {
        exact_name(&path)?;
        if new && secret(&path) {
            if fs::symlink_metadata(root.join(&path)).is_ok() { left.push(path); }
            continue;
        }
        let content = seen.content(root, &path, now).map_err(|error| GitError::new("remote_run_unreadable", format!("ler {path}: {error}")))?;
        if let Some(content) = content { files.insert(path, content); }
    }
    check(&files).map_err(|why| GitError::new("remote_run_files", why))?;
    seen.keep(&files);
    Ok(Snapshot { files, left })
}

/// As posições dos que faltam em `folder` ou estão diferentes lá. O que não se lê conta como diferente.
pub fn missing(folder: &Path, files: &Files, seen: &mut Seen, now: SystemTime) -> Vec<u32> {
    (0..).zip(files).filter(|(_, (path, content))| !matches!(seen.content(folder, path, now), Ok(Some(found)) if found == **content))
        .map(|(at, _)| at).collect()
}

/// O que muda quando alguém grava no arquivo ou o troca por outro.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp { bytes: u64, modified: (i64, i64), changed: (i64, i64), inode: (u64, u64) }

#[cfg(unix)]
pub(crate) fn stamp(meta: &Metadata) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    Some(Stamp { bytes: meta.len(), modified: (meta.mtime(), meta.mtime_nsec()), changed: (meta.ctime(), meta.ctime_nsec()), inode: (meta.dev(), meta.ino()) })
}
#[cfg(not(unix))]
pub(crate) fn stamp(_: &Metadata) -> Option<Stamp> { None }

#[cfg(unix)]
fn runs(meta: &Metadata) -> bool { std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0 }
#[cfg(not(unix))]
fn runs(_: &Metadata) -> bool { false }

/// O SHA-256, lido em pedaços.
pub(crate) fn digest(file: &mut File) -> io::Result<String> {
    let (mut sum, mut part) = (Sha256::new(), vec![0; 128 * 1024]);
    loop {
        match file.read(&mut part)? {
            0 => return Ok(sum.hex()),
            read => sum.update(&part[..read]),
        }
    }
}

/// Os resumos já calculados numa pasta, para não reler o que ninguém mexeu. Não passam de um boot a outro: numa queda de energia
/// o arquivo pode perder o conteúdo e manter tamanho e data.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Seen {
    boot: String,
    files: BTreeMap<String, (Stamp, String)>,
}

impl Seen {
    /// O que não se lê, ou é de outro boot, começa vazio: só custa reler os arquivos.
    pub fn load(path: &Path) -> Self {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        fs::read(path).ok().and_then(|raw| serde_json::from_slice::<Self>(&raw).ok()).filter(|seen| !boot.is_empty() && seen.boot == boot)
            .unwrap_or(Self { boot, files: BTreeMap::new() })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() { crate::private_dir(dir)?; }
        hangar_core::fs::atomic_write(path, &serde_json::to_vec(self).map_err(io::Error::other)?)
    }

    /// O que há em `path`; `None`: nada, ou o que a lista não leva.
    fn content(&mut self, root: &Path, path: &str, now: SystemTime) -> io::Result<Option<Content>> {
        let here = root.join(path);
        let meta = match fs::symlink_metadata(&here) {
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
            meta => meta?,
        };
        if meta.is_symlink() {
            let to = fs::read_link(&here)?.into_os_string().into_string().map_err(|_| io::Error::other("o destino do link não é texto"))?;
            return Ok(Some(Content::Link(to)));
        }
        if !meta.is_file() { return Ok(None); }
        let known = self.files.get(path).filter(|(at, _)| stamp(&meta) == Some(*at)).map(|(_, sha)| sha.clone());
        let sha = match known { Some(sha) => sha, None => self.read(&here, path, now)? };
        Ok(Some(if runs(&meta) { Content::Program(sha) } else { Content::File(sha) }))
    }

    fn read(&mut self, here: &Path, path: &str, now: SystemTime) -> io::Result<String> {
        let mut file = File::open(here)?;
        let before = stamp(&file.metadata()?);
        let sha = digest(&mut file)?;
        let same = stamp(&file.metadata()?) == before;
        let now = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |now| now.as_secs() as i64);
        match before.filter(|at| same && at.modified.0.max(at.changed.0) + QUIET_SECS < now) {
            Some(at) => { self.files.insert(path.to_owned(), (at, sha.clone())); }
            None => { self.files.remove(path); }
        }
        Ok(sha)
    }

    /// Esquece os que saíram da lista.
    pub(crate) fn keep(&mut self, files: &Files) { self.files.retain(|path, _| files.contains_key(path)); }
}

/// Onde a origem guarda os resumos do checkout `root`.
pub fn seen_path(home: &Path, root: &Path) -> PathBuf {
    let name = hangar_core::ids::sha256_hex(root.as_os_str().as_encoded_bytes());
    crate::base_dir(home).join("seen").join(format!("{}.json", &name[..16]))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::Duration;

    use super::*;

    /// Bem depois de qualquer arquivo do teste: nenhum foi mexido há pouco.
    fn later() -> SystemTime { SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000_000) }

    fn sh(cwd: &Path, args: &[&str]) {
        let out = std::process::Command::new("git").arg("-C").arg(cwd)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", "-c", "protocol.file.allow=always"])
            .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn repository(folder: &Path, files: &[(&str, &str)]) {
        fs::create_dir_all(folder).unwrap();
        sh(folder, &["init", "-q", "-b", "main"]);
        for (path, text) in files {
            fs::create_dir_all(folder.join(path).parent().unwrap()).unwrap();
            fs::write(folder.join(path), text).unwrap();
        }
        sh(folder, &["add", "."]);
        sh(folder, &["commit", "-qm", "base"]);
    }

    fn taken(root: &Path) -> Result<Snapshot, GitError> { snapshot(root, &mut Seen::default(), later(), |path| path.ends_with(".key")) }
    fn of(text: &str) -> String { hangar_core::ids::sha256_hex(text.as_bytes()) }

    #[test]
    fn a_submodule_goes_as_it_is_on_disk_and_not_as_the_noted_commit() {
        let dir = tempfile::tempdir().unwrap();
        let (root, library) = (dir.path().join("app"), dir.path().join("library"));
        repository(&library, &[("lib.rs", "um"), (".gitignore", "out\n")]);
        repository(&root, &[("main.rs", "um"), ("gone.rs", "sai")]);
        sh(&root, &["submodule", "add", "-q", &library.to_string_lossy(), "vendor/library"]);
        sh(&root, &["commit", "-qm", "com submodulo"]);
        let inside = root.join("vendor/library");
        fs::write(inside.join("lib.rs"), "dois").unwrap();
        sh(&inside, &["commit", "-qam", "na frente do anotado"]);
        fs::write(inside.join("lib.rs"), "sem commit").unwrap();
        fs::write(inside.join("new.rs"), "novo").unwrap();
        fs::write(inside.join("out"), "ignorado").unwrap();
        fs::write(inside.join("site.key"), "segredo").unwrap();
        fs::remove_file(root.join("gone.rs")).unwrap();
        let got = taken(&root).unwrap();
        assert_eq!(got.files.keys().collect::<Vec<_>>(), [".gitmodules", "main.rs", "vendor/library/.gitignore", "vendor/library/lib.rs", "vendor/library/new.rs"]);
        assert_eq!(got.files["vendor/library/lib.rs"], Content::File(of("sem commit")));
        assert_eq!(got.left, ["vendor/library/site.key"]);
        let tree = git::tree(&root).unwrap();
        assert!(tree.repos.len() == 2 && tree.loose.is_empty());

        // Não iniciado e vazio, não há o que levar; com arquivos, ninguém saberia quais são.
        sh(&root, &["submodule", "--quiet", "deinit", "-f", "vendor/library"]);
        assert_eq!(taken(&root).unwrap().files.len(), 2);
        fs::write(inside.join("lost.rs"), "x").unwrap();
        assert!(taken(&root).is_err());
    }

    #[test]
    fn a_repository_the_project_does_not_have_in_a_commit_is_named_and_its_secrets_stay() {
        let dir = tempfile::tempdir().unwrap();
        let (root, library) = (dir.path().join("app"), dir.path().join("library"));
        repository(&library, &[("lib.rs", "um"), ("site.key", "em commit só lá")]);
        repository(&root, &[("main.rs", "um")]);
        repository(&root.join("tools"), &[("a.rs", "a"), ("b.key", "em commit só lá")]);
        sh(&root.join("tools"), &["submodule", "add", "-q", &library.to_string_lossy(), "library"]);
        sh(&root.join("tools"), &["commit", "-qm", "com submodulo"]);
        let got = taken(&root).unwrap();
        assert_eq!(got.files.keys().collect::<Vec<_>>(), ["main.rs", "tools/.gitmodules", "tools/a.rs", "tools/library/lib.rs"]);
        assert_eq!(got.left, ["tools/b.key", "tools/library/site.key"]);
        assert_eq!(git::tree(&root).unwrap().loose, ["tools/", "tools/library/"]);
        // No stage ainda não é de nenhum commit.
        sh(&root, &["add", "tools"]);
        assert_eq!(git::tree(&root).unwrap().loose, ["tools/", "tools/library/"]);
        sh(&root, &["commit", "-qm", "anotado"]);
        assert!(git::tree(&root).unwrap().loose.is_empty());
    }

    #[test]
    fn a_secret_in_the_place_of_a_submodule_is_in_no_commit() {
        let dir = tempfile::tempdir().unwrap();
        let (root, library) = (dir.path().join("app"), dir.path().join("library"));
        repository(&library, &[("lib.rs", "um")]);
        repository(&root, &[("main.rs", "um")]);
        sh(&root, &["submodule", "add", "-q", &library.to_string_lossy(), "site.key"]);
        sh(&root, &["commit", "-qm", "com submodulo"]);
        fs::remove_dir_all(root.join("site.key")).unwrap();
        fs::write(root.join("site.key"), "segredo").unwrap();
        assert_eq!(taken(&root).unwrap().left, ["site.key"]);
    }

    #[test]
    fn another_worktree_inside_the_project_stays() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        repository(&root, &[("main.rs", "um")]);
        sh(&root, &["worktree", "add", "-q", "-b", "other", "trees/other"]);
        for checkout in [root.clone(), root.join("trees/other")] {
            let tree = git::tree(&checkout).unwrap();
            assert_eq!(tree.files, BTreeMap::from([("main.rs".to_owned(), false)]));
            assert!(tree.repos.len() == 1 && tree.loose.is_empty());
        }
    }

    #[test]
    fn a_secret_stays_until_some_commit_has_it() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path(), &[("fixture.key", "de teste"), ("run.sh", "x")]);
        fs::set_permissions(dir.path().join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        for name in ["new.key", "staged.key", "intended.key"] { fs::write(dir.path().join(name), "segredo").unwrap(); }
        sh(dir.path(), &["add", "staged.key"]);
        sh(dir.path(), &["add", "-N", "intended.key"]);
        let got = taken(dir.path()).unwrap();
        assert_eq!(got.left, ["intended.key", "new.key", "staged.key"]);
        assert_eq!(got.files, Files::from([("fixture.key".into(), Content::File(of("de teste"))), ("run.sh".into(), Content::Program(of("x")))]));
    }

    #[test]
    fn a_link_out_of_the_project_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        repository(dir.path(), &[("src/a.rs", "a")]);
        symlink("../src/a.rs", dir.path().join("src/same")).unwrap();
        assert_eq!(taken(dir.path()).unwrap().files["src/same"], Content::Link("../src/a.rs".into()));
        for to in ["/etc/hostname", "../../x", "a/../../../x"] {
            fs::remove_file(dir.path().join("src/same")).unwrap();
            symlink(to, dir.path().join("src/same")).unwrap();
            assert_eq!(taken(dir.path()).unwrap_err().code, "remote_run_files", "{to}");
        }
    }

    #[test]
    fn what_is_behind_a_folder_turned_into_a_link_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        repository(&root, &[("src/a.rs", "a"), ("other/a.rs", "outro")]);
        fs::remove_dir_all(root.join("src")).unwrap();
        symlink("other", root.join("src")).unwrap();
        assert_eq!(taken(&root).unwrap().files.keys().collect::<Vec<_>>(), ["other/a.rs", "src"]);
    }

    #[test]
    fn a_path_that_came_from_the_network_never_leaves_the_folder() {
        let list = |entries: &[(&str, Content)]| entries.iter().map(|(path, content)| ((*path).to_owned(), content.clone())).collect::<Files>();
        let file = || Content::File(of("x"));
        let link = |to: &str| Content::Link(to.into());
        assert_eq!(check(&list(&[("a/b.rs", file()), ("a/c", link("./b.rs")), (".github/x", file())])), Ok(()));
        for path in ["", "/etc/x", "../x", "a/../../x", "a//b", "./a", "a/", ".git/config", "sub/.GIT/hooks/x", "a\0b"] {
            assert!(check(&list(&[(path, file())])).is_err(), "{path:?}");
        }
        // Gravar no segundo sairia pelo primeiro.
        assert!(check(&list(&[("a", link("b")), ("a/x", file())])).is_err());
        for to in ["", "/etc", "..", "b/../../x", ".git", "b/.GIT/HEAD"] { assert!(check(&list(&[("a", link(to))])).is_err(), "{to:?}"); }
        assert!(check(&list(&[("a", Content::File("curto".into()))])).is_err());
    }

    #[test]
    fn a_digest_is_reused_only_for_a_quiet_file_that_nobody_touched() {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().join("a.rs");
        fs::write(&here, "um").unwrap();
        let mut seen = Seen::default();
        // No mesmo instante em que foi gravado, ele ainda pode mudar com a mesma data.
        let written = fs::metadata(&here).unwrap().modified().unwrap();
        seen.content(dir.path(), "a.rs", written).unwrap();
        assert!(seen.files.is_empty());
        seen.content(dir.path(), "a.rs", later()).unwrap();
        // Trocado à mão, o resumo guardado mostra que o arquivo não foi relido.
        seen.files.get_mut("a.rs").unwrap().1 = "guardado".into();
        assert_eq!(seen.content(dir.path(), "a.rs", later()).unwrap(), Some(Content::File("guardado".into())));
        // Outro arquivo no lugar, com o mesmo tamanho e a mesma data.
        let other = dir.path().join("other");
        fs::write(&other, "ab").unwrap();
        File::options().write(true).open(&other).unwrap().set_modified(written).unwrap();
        fs::rename(&other, &here).unwrap();
        assert_eq!(seen.content(dir.path(), "a.rs", later()).unwrap(), Some(Content::File(of("ab"))));
    }

    #[test]
    fn digests_of_another_boot_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.rs"), "um").unwrap();
        let note = dir.path().join("seen.json");
        let mut seen = Seen::load(&note);
        seen.content(dir.path(), "a.rs", later()).unwrap();
        seen.save(&note).unwrap();
        assert_eq!(Seen::load(&note).files.len(), 1);
        seen.boot = "outro".into();
        seen.save(&note).unwrap();
        assert!(Seen::load(&note).files.is_empty());
    }
}
