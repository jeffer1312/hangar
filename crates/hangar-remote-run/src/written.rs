//! O que o comando gravou na cópia. Nada disso volta à origem: o teste que gera um arquivo sairia verde sem ele.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

use hangar_machine_move::{git, git_copy};

use crate::copies::Copy;
use crate::manifest::{self, Files, Seen, Stamp};

/// Quantos caminhos a origem recebe.
const SHOWN: usize = 20;

/// A cópia antes do comando.
pub struct Before<'a> {
    copy: &'a Copy,
    /// A lista da origem. `None`: o código veio pelo git.
    files: Option<Files>,
    /// O que veio da origem.
    sent: BTreeSet<String>,
    /// O que não se olha, relativo à cópia: onde o comando compila e o `.git`.
    skip: Vec<PathBuf>,
    /// O resto que já estava aqui: a limpeza deixa toda pasta `target`, mesmo a de outro comando.
    others: BTreeMap<String, Option<Stamp>>,
}

impl<'a> Before<'a> {
    pub fn take(copy: &'a Copy, files: Option<Files>, mut skip: Vec<PathBuf>) -> io::Result<Self> {
        let sent = match &files {
            Some(files) => files.keys().cloned().collect(),
            None => {
                skip.push(".git".into());
                git::listed(&copy.folder).map_err(io::Error::other)?.into_iter().collect()
            }
        };
        let mut before = Self { copy, files, sent, skip, others: BTreeMap::new() };
        before.others = before.others_now()?;
        Ok(before)
    }

    /// Os primeiros que nasceram, mudaram de conteúdo ou, vindos da origem, sumiram.
    pub fn written(&self) -> io::Result<Vec<String>> {
        let mut wrote: Vec<String> = match &self.files {
            Some(files) => {
                let changed = manifest::missing(&self.copy.folder, files, &mut Seen::load(&self.copy.note("seen")), SystemTime::UNIX_EPOCH);
                manifest::at(files, &changed).into_iter().map(|(_, path, _)| path.to_owned()).collect()
            }
            None => git_copy::changed(&self.copy.folder).map_err(io::Error::other)?,
        };
        wrote.extend(self.others_now()?.into_iter().filter(|(path, stamp)| self.others.get(path) != Some(stamp)).map(|(path, _)| path));
        wrote.truncate(SHOWN);
        Ok(wrote)
    }

    fn others_now(&self) -> io::Result<BTreeMap<String, Option<Stamp>>> {
        let (mut found, mut folders) = (BTreeMap::new(), vec![PathBuf::new()]);
        while let Some(inside) = folders.pop() {
            for entry in fs::read_dir(self.copy.folder.join(&inside))? {
                let entry = entry?;
                let path = inside.join(entry.file_name());
                if self.skip.contains(&path) { continue; }
                if entry.file_type()?.is_dir() { folders.push(path); continue; }
                let name = path.to_string_lossy().into_owned();
                if !self.sent.contains(&name) { found.insert(name, manifest::stamp(&entry.metadata()?)); }
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::copies;
    use crate::manifest::snapshot;
    use crate::protocol::RunRequest;

    /// Uma cópia pronta, com mudança que nenhum commit tem. `by_files`: ela veio por lista.
    struct Case { _home: tempfile::TempDir, copy: Copy, files: Option<Files> }

    impl Case {
        fn new(by_files: bool) -> Self {
            let home = tempfile::tempdir().unwrap();
            let request = RunRequest {
                id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(), argv: vec!["cargo".into(), "test".into()],
                cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: None,
            };
            let copy = copies::take(home.path(), &request, by_files, || Some(u64::MAX)).unwrap().unwrap();
            fs::create_dir_all(&copy.folder).unwrap();
            let mut case = Self { _home: home, copy, files: None };
            for (path, text) in [(".gitignore", "target\nmade\n"), ("Cargo.lock", "um"), ("src/a.rs", "um")] { case.put(path, text); }
            case.git(&["init", "-q"]);
            case.git(&["add", "."]);
            case.git(&["commit", "-qm", "base"]);
            case.put("src/a.rs", "sem commit");
            case.git(&["add", "."]);
            if by_files {
                case.files = Some(snapshot(&case.copy.folder, &mut Seen::default(), SystemTime::UNIX_EPOCH, |_| false).unwrap().files);
                fs::remove_dir_all(case.copy.folder.join(".git")).unwrap();
            }
            case
        }

        fn git(&self, args: &[&str]) {
            let out = std::process::Command::new("git").arg("-C").arg(&self.copy.folder)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        }

        fn put(&self, path: &str, text: &str) {
            let path = self.copy.folder.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// O que se diz de um comando que faz `work`.
        fn after(&self, work: impl FnOnce()) -> Vec<String> {
            let before = Before::take(&self.copy, self.files.clone(), vec!["target".into()]).unwrap();
            work();
            before.written().unwrap()
        }
    }

    #[test]
    fn a_tree_already_changed_is_clean_while_the_command_writes_nothing() {
        for by_files in [false, true] {
            let case = Case::new(by_files);
            assert!(case.after(|| ()).is_empty(), "{by_files}");
            assert!(case.after(|| for path in ["target/debug/x", "target/CACHEDIR.TAG"] { case.put(path, "x"); }).is_empty(), "{by_files}");
            let touched = || fs::File::options().write(true).open(case.copy.folder.join("src/a.rs")).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
            assert!(case.after(touched).is_empty(), "{by_files}: só a data mudou");
        }
    }

    #[test]
    fn whatever_the_command_leaves_in_the_project_is_named() {
        for by_files in [false, true] {
            let case = Case::new(by_files);
            assert_eq!(case.after(|| case.put("src/a.rs", "mudou de novo")), ["src/a.rs"], "{by_files}");
            let case = Case::new(by_files);
            assert_eq!(case.after(|| case.put("Cargo.lock", "outras versões")), ["Cargo.lock"], "{by_files}");
            let case = Case::new(by_files);
            assert_eq!(case.after(|| fs::remove_file(case.copy.folder.join("src/a.rs")).unwrap()), ["src/a.rs"], "{by_files}");
            let case = Case::new(by_files);
            // Novo, ignorado e numa pasta que só tem o nome da de compilar.
            assert_eq!(case.after(|| for path in ["new.ts", "made", "src/target/x"] { case.put(path, "x"); }), ["made", "new.ts", "src/target/x"], "{by_files}");
            let case = Case::new(by_files);
            assert_eq!(case.after(|| for at in 0..30 { case.put(&format!("made/{at}"), "x"); }).len(), SHOWN);
        }
    }

    #[test]
    fn the_build_of_another_command_is_not_of_this_one() {
        let case = Case::new(false);
        case.put("tools/target/debug/x", "de antes");
        assert!(case.after(|| ()).is_empty());
        assert_eq!(case.after(|| case.put("tools/target/debug/x", "deste")), ["tools/target/debug/x"]);
    }
}
