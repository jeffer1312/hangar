//! A cópia deixada igual à lista de arquivos da origem. Quem diz o que falta é o disco, e não o que se lembra ter gravado.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::SystemTime;

use hangar_core::fs::remove_tree;

use crate::copies::Copy;
use crate::manifest::{self, Content, Files, Seen, folders_of};

/// O que já foi compilado fica.
const BUILD: &str = "target";

/// O `build.rs` que não diz o que lê roda de novo quando um arquivo do pacote muda, e sem o `.git` o cargo não olha estes.
fn unwatched(path: &str) -> bool { path.split('/').any(|name| name.starts_with('.') || name == BUILD) }

/// Renova a data de cada `Cargo.toml` que já está certo na cópia: esse o cargo sempre olha, e os outros chegam novos.
fn renew(copy: &Copy, files: &Files, missing: &[u32], now: SystemTime) -> io::Result<()> {
    let kept = (0..).zip(files.keys()).filter(|(at, path)| (*path == "Cargo.toml" || path.ends_with("/Cargo.toml")) && missing.binary_search(at).is_err());
    for (_, path) in kept { touch(&copy.folder.join(path), now)?; }
    Ok(())
}

/// Segue link: só serve a um caminho que já está como a lista diz. O que não abre, o cargo também não lê.
fn touch(path: &Path, now: SystemTime) -> io::Result<()> { File::open(path).map_or(Ok(()), |file| file.set_modified(now)) }

/// A lista já anotada, o que sobrava já apagado e o que ainda falta chegar.
pub struct Mirror<'a> {
    copy: &'a Copy,
    files: &'a Files,
    seen: Seen,
    pub missing: Vec<u32>,
}

/// Os caminhos que o Hangar pode ter gravado na cópia.
fn written(copy: &Copy) -> io::Result<Vec<String>> {
    match fs::read(copy.note("list")) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn note_list<'a>(copy: &Copy, paths: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let paths: BTreeSet<&str> = paths.collect();
    hangar_core::fs::atomic_write(&copy.note("list"), &serde_json::to_vec(&paths).map_err(io::Error::other)?)
}

fn folders<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeSet<&'a str> { paths.flat_map(folders_of).collect() }

impl<'a> Mirror<'a> {
    /// `files` já passou pelo `manifest::check`.
    pub fn begin(copy: &'a Copy, files: &'a Files, now: SystemTime) -> io::Result<Self> {
        let mut seen = Seen::load(&copy.note("seen"));
        // Os resumos só voltam no `finish`: quem cair antes dele deixa uma cópia incerta, que a próxima vez lê inteira.
        copy.forget("seen")?;
        let before = written(copy)?;
        note_list(copy, before.iter().chain(files.keys()).map(String::as_str))?;
        fs::create_dir_all(&copy.folder)?;
        let extra = Extra { root: &copy.folder, files, folders: folders(files.keys().map(String::as_str)), before: folders(before.iter().map(String::as_str)) };
        extra.remove("")?;
        let missing = manifest::missing(&copy.folder, files, &mut seen, now);
        // Antes de gravar: quem cair no meio renova de novo, porque a lista de antes só sai da anotação no `finish`.
        let gone = before.iter().filter(|path| !files.contains_key(*path)).map(String::as_str);
        if gone.chain(manifest::at(files, &missing).into_iter().map(|(_, path, _)| path)).any(unwatched) { renew(copy, files, &missing, now)?; }
        Ok(Self { copy, files, seen, missing })
    }

    /// Os que faltavam estão em `from`, pela posição, como a lista diz. Nada entra na cópia antes disto.
    pub fn arrived(&self, from: &Path) -> Result<(), String> {
        for (at, path, content) in manifest::at(self.files, &self.missing) {
            let (Content::File(sha) | Content::Program(sha)) = content else { continue };
            let found = File::open(from.join(at.to_string())).and_then(|mut file| manifest::digest(&mut file));
            if found.ok().as_ref() != Some(sha) { return Err(format!("{path} mudou durante o envio")); }
        }
        Ok(())
    }

    /// Põe o que chegou no lugar e confere tudo.
    pub fn finish(mut self, from: &Path, now: SystemTime) -> io::Result<()> {
        for (at, path, content) in manifest::at(self.files, &self.missing) {
            let target = self.copy.folder.join(path);
            if let Some(folder) = target.parent() { fs::create_dir_all(folder)?; }
            let mode = match content {
                Content::Link(to) => {
                    if fs::symlink_metadata(&target).is_ok() { fs::remove_file(&target)?; }
                    std::os::unix::fs::symlink(to, &target)?;
                    continue;
                }
                Content::File(_) => 0o644,
                Content::Program(_) => 0o755,
            };
            let sent = from.join(at.to_string());
            hangar_core::fs::chmod(&sent, mode)?;
            // A troca nunca escreve através de um link que esteja no lugar.
            fs::rename(sent, target)?;
        }
        // O cargo olha a data do destino, e um mais velho que a última compilação passaria por igual.
        for (_, path, content) in manifest::at(self.files, &self.missing) { if matches!(content, Content::Link(_)) { touch(&self.copy.folder.join(path), now)?; } }
        let wrong = manifest::missing(&self.copy.folder, self.files, &mut self.seen, now);
        if let Some((_, path, _)) = manifest::at(self.files, &wrong).first() { return Err(io::Error::other(format!("{path} não ficou igual ao da origem"))); }
        note_list(self.copy, self.files.keys().map(String::as_str))?;
        self.seen.keep(self.files);
        self.seen.save(&self.copy.note("seen"))
    }
}

/// O que está na cópia e a lista não tem.
struct Extra<'a> {
    root: &'a Path,
    files: &'a Files,
    /// As pastas da lista, e as das listas de antes.
    folders: BTreeSet<&'a str>,
    before: BTreeSet<&'a str>,
}

impl Extra<'_> {
    /// Apaga sem seguir link. Depois, no caminho de um arquivo da lista só há pastas de verdade.
    fn remove(&self, inside: &str) -> io::Result<()> {
        for entry in fs::read_dir(self.root.join(inside))? {
            let entry = entry?;
            let folder = entry.file_type()?.is_dir();
            let name = entry.file_name();
            let path = name.to_str().map(|name| format!("{inside}{name}")).unwrap_or_default();
            let listed = self.folders.contains(path.as_str());
            let stays = if listed { folder } else if self.files.contains_key(&path) { !folder } else {
                // Uma pasta do projeto também pode se chamar assim: a que já recebeu arquivos da origem não é só compilado.
                folder && name == BUILD && !self.before.contains(path.as_str())
            };
            if !stays { remove_tree(&entry.path())?; } else if listed { self.remove(&format!("{path}/"))?; }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;
    use crate::copies;
    use crate::manifest::{Snapshot, at, snapshot};
    use crate::protocol::RunRequest;

    fn later() -> SystemTime { SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000_000) }

    /// Um projeto sem `origin` e a cópia dele noutra máquina.
    struct Case { dir: tempfile::TempDir, copy: Copy }

    impl Case {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let work = dir.path().join("work");
            fs::create_dir_all(work.join("src")).unwrap();
            let out = std::process::Command::new("git").arg("-C").arg(&work).args(["init", "-q"]).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success());
            for (path, text) in [(".gitignore", "target\n"), ("src/a.rs", "a"), ("src/b.rs", "b")] { fs::write(work.join(path), text).unwrap(); }
            let request = RunRequest {
                id: "a".repeat(32), from: "nb".into(), origin: String::new(), checkout: "/h/b".into(), argv: vec!["cargo".into(), "test".into()],
                cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: Some("/h/b".into()),
            };
            let copy = copies::take(dir.path(), &request, true, || Some(u64::MAX)).unwrap().unwrap();
            Self { dir, copy }
        }

        fn work(&self, path: &str) -> PathBuf { self.dir.path().join("work").join(path) }
        fn there(&self, path: &str) -> PathBuf { self.copy.folder.join(path) }

        fn list(&self) -> Files {
            let Snapshot { files, .. } = snapshot(&self.work(""), &mut Seen::default(), later(), |_| false).unwrap();
            files
        }

        /// O que viajou.
        fn pack(&self, files: &Files, missing: &[u32]) -> (tempfile::TempDir, Vec<String>) {
            let from = tempfile::tempdir_in(self.dir.path()).unwrap();
            let mut sent = Vec::new();
            for (at, path, content) in at(files, missing) {
                if !matches!(content, Content::Link(_)) { fs::copy(self.work(path), from.path().join(at.to_string())).unwrap(); }
                sent.push(path.to_owned());
            }
            (from, sent)
        }

        fn send(&self) -> Vec<String> {
            let files = self.list();
            let mirror = Mirror::begin(&self.copy, &files, later()).unwrap();
            let (from, sent) = self.pack(&files, &mirror.missing);
            mirror.arrived(from.path()).unwrap();
            mirror.finish(from.path(), later()).unwrap();
            assert_eq!(manifest::missing(&self.copy.folder, &files, &mut Seen::default(), later()), [0u32; 0]);
            sent
        }
    }

    #[test]
    fn only_what_differs_travels_and_what_left_the_origin_leaves_the_copy() {
        let case = Case::new();
        assert_eq!(case.send(), [".gitignore", "src/a.rs", "src/b.rs"]);
        let kept = fs::metadata(case.there("src/a.rs")).unwrap().modified().unwrap();
        fs::create_dir_all(case.there("target/debug")).unwrap();
        fs::write(case.there("target/debug/x"), "compilado").unwrap();
        // Sobras de um teste, e um arquivo que ele estragou.
        fs::create_dir_all(case.there("made/deep")).unwrap();
        fs::write(case.there("src/made.txt"), "x").unwrap();
        fs::write(case.there(".gitignore"), "estragado").unwrap();
        fs::remove_file(case.work("src/b.rs")).unwrap();
        fs::set_permissions(case.work("src/a.rs"), fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(case.work("src/c.rs"), "c").unwrap();
        assert_eq!(case.send(), [".gitignore", "src/c.rs"]);
        for gone in ["src/b.rs", "src/made.txt", "made"] { assert!(!case.there(gone).exists(), "{gone}"); }
        assert!(case.there("target/debug/x").exists());
        assert_eq!(fs::metadata(case.there("src/a.rs")).unwrap().modified().unwrap(), kept, "regravado, o cargo recompilaria");

        fs::set_permissions(case.work("src/a.rs"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(case.send(), ["src/a.rs"]);
        assert!(case.send().is_empty());
    }

    #[test]
    fn a_fall_after_the_list_is_noted_leaves_the_copy_uncertain_and_the_next_one_repairs_it() {
        let case = Case::new();
        case.send();
        assert!(case.copy.note("seen").exists());
        // Uma pasta `target` que é do projeto, e não do cargo.
        fs::create_dir_all(case.work("src/target")).unwrap();
        fs::write(case.work("src/target/x.rs"), "x").unwrap();
        fs::write(case.work(".gitignore"), "/target\n").unwrap();
        let files = case.list();
        drop(Mirror::begin(&case.copy, &files, later()).unwrap());
        assert!(!case.copy.note("seen").exists(), "a próxima vez lê tudo");
        // Parte do que ia ser gravado chegou ao disco.
        fs::create_dir_all(case.there("src/target")).unwrap();
        fs::write(case.there("src/target/x.rs"), "metade").unwrap();
        fs::write(case.there("src/a.rs"), "").unwrap();
        fs::remove_dir_all(case.work("src/target")).unwrap();
        assert_eq!(case.send(), [".gitignore", "src/a.rs"]);
        assert!(!case.there("src/target").exists(), "a lista anotada diz que aquele `target` não é compilado");
        assert!(case.copy.note("seen").exists());
    }

    #[test]
    fn a_file_that_changes_while_it_is_sent_stops_everything_before_the_copy_is_touched() {
        let case = Case::new();
        case.send();
        fs::write(case.work("src/a.rs"), "um").unwrap();
        let files = case.list();
        let mirror = Mirror::begin(&case.copy, &files, later()).unwrap();
        fs::write(case.work("src/a.rs"), "dois").unwrap();
        let (from, _) = case.pack(&files, &mirror.missing);
        assert!(mirror.arrived(from.path()).unwrap_err().contains("src/a.rs"));
        drop(mirror);
        assert_eq!(fs::read_to_string(case.there("src/a.rs")).unwrap(), "a");
        assert_eq!(case.send(), ["src/a.rs"]);
        // O que nem chegou também não passa.
        fs::write(case.work("src/a.rs"), "tres").unwrap();
        let files = case.list();
        assert!(Mirror::begin(&case.copy, &files, later()).unwrap().arrived(tempfile::tempdir().unwrap().path()).is_err());
    }

    #[test]
    fn a_link_left_in_the_copy_never_takes_a_write_or_a_removal_outside() {
        let case = Case::new();
        case.send();
        let outside = case.dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        for name in ["a.rs", "keep"] { fs::write(outside.join(name), "de fora").unwrap(); }
        fs::remove_dir_all(case.there("src")).unwrap();
        symlink(&outside, case.there("src")).unwrap();
        symlink(&outside, case.there("target")).unwrap();
        fs::remove_file(case.there(".gitignore")).unwrap();
        symlink(outside.join("keep"), case.there(".gitignore")).unwrap();
        assert_eq!(case.send(), [".gitignore", "src/a.rs", "src/b.rs"]);
        for name in ["a.rs", "keep"] { assert_eq!(fs::read_to_string(outside.join(name)).unwrap(), "de fora"); }
        assert!(!outside.join("b.rs").exists() && fs::symlink_metadata(case.there("target")).is_err());
    }

    #[test]
    fn what_the_cargo_does_not_watch_makes_every_manifest_new() {
        let case = Case::new();
        fs::write(case.work("Cargo.toml"), "[package]").unwrap();
        fs::write(case.work("src/.data"), "um").unwrap();
        case.send();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        // O `Cargo.toml` da cópia ficou novo com este envio.
        let renewed = || {
            File::open(case.there("Cargo.toml")).unwrap().set_modified(old).unwrap();
            case.send();
            fs::metadata(case.there("Cargo.toml")).unwrap().modified().unwrap() != old
        };
        assert!(!renewed());
        fs::write(case.work("src/a.rs"), "outro").unwrap();
        assert!(!renewed(), "este o cargo vê");
        fs::write(case.work("src/.data"), "dois").unwrap();
        assert!(renewed());
        fs::remove_file(case.work("src/.data")).unwrap();
        assert!(renewed());
        // Uma pasta `target` com arquivos do projeto.
        fs::write(case.work(".gitignore"), "").unwrap();
        fs::create_dir(case.work("target")).unwrap();
        case.send();
        fs::write(case.work("target/x"), "x").unwrap();
        assert!(renewed());
    }

    #[test]
    fn a_link_that_changes_its_target_makes_the_target_new() {
        let case = Case::new();
        symlink("src/a.rs", case.work("link")).unwrap();
        case.send();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for name in ["src/a.rs", "src/b.rs"] { File::open(case.there(name)).unwrap().set_modified(old).unwrap(); }
        fs::remove_file(case.work("link")).unwrap();
        symlink("src/b.rs", case.work("link")).unwrap();
        assert_eq!(case.send(), ["link"]);
        let modified = |name: &str| fs::metadata(case.there(name)).unwrap().modified().unwrap();
        assert!(modified("src/b.rs") != old && modified("src/a.rs") == old);
    }

    #[test]
    fn links_and_files_trade_places() {
        let case = Case::new();
        symlink("src/a.rs", case.work("link")).unwrap();
        case.send();
        assert_eq!(fs::read_link(case.there("link")).unwrap(), Path::new("src/a.rs"));
        // O link vira pasta, e a pasta vira arquivo.
        fs::remove_file(case.work("link")).unwrap();
        fs::create_dir(case.work("link")).unwrap();
        fs::write(case.work("link/x"), "x").unwrap();
        fs::remove_dir_all(case.work("src")).unwrap();
        fs::write(case.work("src"), "arquivo").unwrap();
        assert_eq!(case.send(), ["link/x", "src"]);
    }
}
