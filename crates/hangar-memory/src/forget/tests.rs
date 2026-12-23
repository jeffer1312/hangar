use std::fs;
use std::path::Path;

use super::{add, forget_local, forgotten, read, valid};
use crate::Error;
use crate::layer::Layer;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn note(dir: &Path) {
    fs::create_dir_all(dir.join("decisions")).unwrap();
    fs::write(dir.join("decisions/regra.md"), "uma nota").unwrap();
}

fn meta(dir: &Path, id: &str) {
    fs::create_dir_all(dir.join(".hangar")).unwrap();
    fs::write(dir.join(".hangar/project.json"), format!(r#"{{"id":"{id}"}}"#)).unwrap();
}

fn registry(private: &Path, entries: &[(&str, &str)]) {
    let map: serde_json::Map<String, serde_json::Value> = entries
        .iter()
        .map(|(id, dir)| ((*id).to_owned(), serde_json::json!({"dir": dir, "label": dir})))
        .collect();
    fs::write(private.join(".hangar-projects.json"), serde_json::to_vec(&map).unwrap()).unwrap();
}

fn ids(root: &Path) -> Vec<String> {
    crate::project::list_projects(root).unwrap().into_iter().map(|p| p.id).collect()
}

#[test]
fn forgetting_removes_every_folder_of_the_project_and_keeps_the_others() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    note(&private.join("meu-app"));
    meta(&private.join("meu-app"), A);
    note(&private.join(A));
    note(&private.join("copia-antiga"));
    meta(&private.join("copia-antiga"), A);
    note(&private.join("outro"));
    meta(&private.join("outro"), B);
    registry(&private, &[(A, "meu-app"), (B, "outro")]);

    forget_local(root, A).unwrap();

    for gone in ["meu-app", A, "copia-antiga"] {
        assert!(!private.join(gone).exists(), "{gone} apagada");
    }
    assert!(private.join("outro/decisions/regra.md").is_file());
    assert_eq!(ids(root), vec![B.to_owned()]);
    let registry = fs::read_to_string(private.join(".hangar-projects.json")).unwrap();
    assert!(!registry.contains(A) && registry.contains(B));
    let index = fs::read_to_string(private.join("index.md")).unwrap();
    assert!(!index.contains("meu-app/index.md") && index.contains("outro/index.md"));
}

#[test]
fn a_registry_entry_pointing_at_another_project_keeps_that_folder() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    note(&private.join("meu-app"));
    meta(&private.join("meu-app"), B);
    registry(&private, &[(A, "meu-app")]);
    forget_local(root, A).unwrap();
    assert!(private.join("meu-app/decisions/regra.md").is_file(), "a pasta é do outro projeto");
    assert!(!fs::read_to_string(private.join(".hangar-projects.json")).unwrap().contains(A));
}

#[test]
fn an_unreadable_registry_does_not_wipe_the_root_index() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    meta(&private.join(A), A);
    fs::write(private.join(".hangar-projects.json"), "{quebrado").unwrap();
    fs::write(private.join("index.md"), "* [outro](outro/index.md)\n").unwrap();
    forget_local(root, A).unwrap();
    assert!(!private.join(A).exists());
    assert!(fs::read_to_string(private.join("index.md")).unwrap().contains("outro/index.md"));
}

#[test]
fn a_hex_folder_without_registry_entry_is_removed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    meta(&root.join("private").join(A), A);
    forget_local(root, A).unwrap();
    assert!(!root.join("private").join(A).exists());
    assert!(ids(root).is_empty());
}

#[test]
fn forgetting_an_absent_project_is_not_an_error() {
    let temp = tempfile::tempdir().unwrap();
    forget_local(temp.path(), A).unwrap();
    fs::create_dir_all(temp.path().join("private")).unwrap();
    forget_local(temp.path(), A).unwrap();
}

#[cfg(unix)]
#[test]
fn a_symlinked_folder_is_refused_without_touching_the_target() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let target = root.join("fora");
    note(&target);
    fs::create_dir_all(root.join("private")).unwrap();
    std::os::unix::fs::symlink(&target, root.join("private").join(A)).unwrap();
    assert!(matches!(forget_local(root, A), Err(Error::Invalid)));
    assert!(target.join("decisions/regra.md").is_file());
}

#[test]
fn layers_and_malformed_ids_are_never_forgotten() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let personal = Layer::Personal.id().unwrap();
    note(&root.join("private/_pessoal"));
    for id in [personal.as_str(), "curto", &A.to_uppercase()] {
        assert!(!valid(id), "{id}");
        assert!(matches!(forget_local(root, id), Err(Error::Invalid)));
    }
    assert!(matches!(add(root, &[A.to_owned(), personal]), Err(Error::Invalid)));
    assert!(!forgotten(root, A).unwrap(), "um id inválido recusa a lista inteira");
    assert!(root.join("private/_pessoal/decisions/regra.md").is_file());
}

#[test]
fn the_list_only_grows_and_needs_no_memory_settings() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("memory");
    add(&root, &[A.to_owned()]).unwrap();
    add(&root, &[B.to_owned(), A.to_owned()]).unwrap();
    assert!(forgotten(&root, A).unwrap() && forgotten(&root, B).unwrap());
    assert_eq!(read(&root).unwrap().ids.len(), 2);
}

#[test]
fn leftovers_are_the_listed_ids_that_still_have_a_folder_or_entry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    meta(&private.join(A), A);
    fs::create_dir_all(&private).unwrap();
    registry(&private, &[(B, "sem-pasta")]);
    assert!(super::leftovers(root).unwrap().is_empty(), "lista vazia");
    add(root, &[A.to_owned(), B.to_owned()]).unwrap();
    assert_eq!(super::leftovers(root).unwrap(), vec![A.to_owned(), B.to_owned()]);
    forget_local(root, A).unwrap();
    forget_local(root, B).unwrap();
    assert!(super::leftovers(root).unwrap().is_empty());
}

#[test]
fn an_unreadable_list_is_unavailable_not_empty() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("forgotten.json"), "{quebrado").unwrap();
    assert!(matches!(forgotten(temp.path(), A), Err(Error::Unavailable)));
    assert!(matches!(add(temp.path(), &[A.to_owned()]), Err(Error::Unavailable)));
}

#[test]
fn an_unreadable_folder_of_another_project_does_not_hold_back_the_removal() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    note(&private.join("meu-app"));
    meta(&private.join("meu-app"), A);
    fs::create_dir_all(private.join("quebrado/.hangar/project.json")).unwrap();
    registry(&private, &[(A, "meu-app")]);
    add(root, &[A.to_owned()]).unwrap();
    assert!(forget_local(root, A).is_err(), "a pasta ilegível continua sendo falha");
    assert!(!private.join("meu-app").exists());
    assert!(private.join("quebrado").is_dir());
    assert_eq!(super::leftovers(root).unwrap(), vec![A.to_owned()], "a próxima volta tenta de novo");
}

#[test]
fn a_folder_named_after_the_id_that_belongs_to_another_project_stays() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    note(&private.join(A));
    meta(&private.join(A), B);
    add(root, &[A.to_owned()]).unwrap();
    forget_local(root, A).unwrap();
    assert!(private.join(A).join("decisions/regra.md").is_file());
    assert!(super::leftovers(root).unwrap().is_empty(), "a pasta é do outro projeto");
}

#[cfg(unix)]
#[test]
fn a_symlink_named_after_a_listed_id_is_a_leftover() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let target = root.join("fora");
    note(&target);
    fs::create_dir_all(root.join("private")).unwrap();
    std::os::unix::fs::symlink(&target, root.join("private").join(A)).unwrap();
    add(root, &[A.to_owned()]).unwrap();
    assert_eq!(super::leftovers(root).unwrap(), vec![A.to_owned()]);
}

#[test]
fn a_folder_the_registry_also_gives_to_another_project_stays() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    note(&private.join("meu-app"));
    registry(&private, &[(A, "meu-app"), (B, "meu-app")]);
    forget_local(root, A).unwrap();
    assert!(private.join("meu-app/decisions/regra.md").is_file());
}

#[test]
fn an_unreadable_folder_with_a_known_owner_does_not_fail_the_removal() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    note(&private.join("meu-app"));
    meta(&private.join("meu-app"), A);
    fs::create_dir_all(private.join("quebrado/.hangar/project.json")).unwrap();
    registry(&private, &[(A, "meu-app"), (B, "quebrado")]);
    forget_local(root, A).unwrap();
    assert!(!private.join("meu-app").exists() && private.join("quebrado").is_dir());
}

#[test]
fn an_unreadable_legacy_folder_does_not_block_opening_the_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    fs::create_dir_all(private.join(A).join(".hangar/project.json")).unwrap();
    assert!(crate::project::open_store_with_label(root, A, Some("meu-app")).is_ok());
}
