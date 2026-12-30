use std::fs;
use std::path::Path;

use hangar_machine_move::archive;
use hangar_machine_move::extra::{ExtraFile, arrived, collect, items, place, without};

fn folder() -> tempfile::TempDir { tempfile::Builder::new().prefix("extra-").tempdir().unwrap() }

fn put(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn chosen(items: &[&str]) -> Vec<String> { items.iter().map(|item| (*item).to_owned()).collect() }

/// Leva o que foi escolhido pelo pacote de verdade e devolve o que chegou na extração.
fn sent(here: &Path, base: &Path, items: &[&str]) -> (std::path::PathBuf, Vec<ExtraFile>) {
    let found = collect(here, &chosen(items)).unwrap();
    let named: Vec<(String, &Path)> = found.iter().filter(|(file, _)| file.link.is_none()).map(|(file, path)| (file.packed(), path.as_path())).collect();
    let entries: Vec<(&str, &Path)> = named.iter().map(|(name, path)| (name.as_str(), *path)).collect();
    archive::pack(&base.join("p.tar"), &entries).unwrap();
    let unpacked = base.join("unpacked");
    archive::unpack(&base.join("p.tar"), &unpacked).unwrap();
    (unpacked, found.into_iter().map(|(file, _)| file).collect())
}

#[test]
fn only_the_chosen_items_arrive_and_nothing_there_is_replaced() {
    let (here, there, base) = (folder(), folder(), folder());
    for (path, text) in [("planos/a.md", "a"), ("planos/fundo/b.md", "b"), (".env", "x"), ("node_modules/m.js", "m")] { put(here.path(), path, text); }
    put(there.path(), "planos/a.md", "de lá");
    let (unpacked, files) = sent(here.path(), base.path(), &["planos/", ".env", "sumiu.log"]);
    arrived(&unpacked, &files).unwrap();
    assert!(place(&unpacked, there.path(), &files).unwrap().is_empty());
    let read = |path: &str| fs::read_to_string(there.path().join(path)).ok();
    assert_eq!((read("planos/a.md").as_deref(), read("planos/fundo/b.md").as_deref(), read(".env").as_deref()), (Some("de lá"), Some("b"), Some("x")));
    assert_eq!(read("node_modules/m.js"), None);
    assert_eq!(fs::read_to_string(here.path().join(".env")).unwrap(), "x", "a origem fica como estava");
}

/// Só o item que mudou aqui troca de impressão, e só os arquivos do que já está lá saem do pacote.
#[test]
fn an_item_is_the_same_until_something_in_it_changes() {
    let here = folder();
    for (path, text) in [("planos/a.md", "a"), (".env", "x")] { put(here.path(), path, text); }
    let all = chosen(&["planos/", ".env"]);
    let now = || { let found = collect(here.path(), &all).unwrap(); (items(&all, &found), found) };
    let (before, _) = now();
    assert_eq!(now().0, before);
    put(here.path(), "planos/novo.md", "novo");
    let (after, found) = now();
    assert_eq!((after[".env"] == before[".env"], after["planos/"] == before["planos/"], after["planos/"].bytes), (true, false, 5));
    let left: Vec<String> = without(found, &[".env".to_owned()].into()).into_iter().map(|(file, _)| file.path).collect();
    assert_eq!((left.len(), left.iter().any(|path| path == ".env")), (2, false), "{left:?}");
}

#[test]
fn a_path_that_leaves_the_folder_or_is_missing_in_the_package_is_refused() {
    let base = folder();
    put(base.path(), "files/ok", "x");
    let file = |path: &str| ExtraFile { path: path.into(), bytes: 1, mode: None, link: None };
    assert!(arrived(base.path(), &[file("ok")]).is_ok());
    for bad in ["../ok", "/ok", "a\\..\\ok", "c:ok", "", "falta"] {
        assert_eq!(arrived(base.path(), &[file(bad)]).unwrap_err().code, Some("machine_move_files_corrupt"), "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn links_and_permissions_survive_and_no_file_goes_through_a_link() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (here, there, base) = (folder(), folder(), folder());
    put(here.path(), "node_modules/m/cli.js", "x");
    fs::set_permissions(here.path().join("node_modules/m/cli.js"), PermissionsExt::from_mode(0o750)).unwrap();
    fs::create_dir_all(here.path().join("node_modules/.bin")).unwrap();
    symlink("../m/cli.js", here.path().join("node_modules/.bin/cli")).unwrap();
    let (unpacked, files) = sent(here.path(), base.path(), &["node_modules/"]);
    place(&unpacked, there.path(), &files).unwrap();
    let link = there.path().join("node_modules/.bin/cli");
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("../m/cli.js"));
    assert_eq!(fs::metadata(&link).unwrap().permissions().mode() & 0o777, 0o750);

    let (outside, through) = (folder(), folder());
    symlink(outside.path(), through.path().join("node_modules")).unwrap();
    fs::remove_dir_all(&unpacked).unwrap();
    let (unpacked, files) = sent(here.path(), base.path(), &["node_modules/"]);
    assert!(place(&unpacked, through.path(), &files).is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0, "nada foi escrito fora da pasta");
}
