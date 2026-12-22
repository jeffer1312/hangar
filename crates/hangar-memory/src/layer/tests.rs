use std::fs;
use std::path::Path;

use super::*;
use crate::store::{Draft, Kind};

fn draft(id: Option<&str>, title: &str, body: &str) -> Draft {
    Draft {
        id: id.map(str::to_owned),
        title: title.into(),
        body: body.into(),
        kind: Kind::Decision,
        ..Draft::default()
    }
}

#[test]
fn qualified_ids_round_trip_and_keep_project_ids_bare() {
    assert_eq!(split("decisions/x"), (Layer::Project, "decisions/x"));
    assert_eq!(split("pessoal:decisions/x"), (Layer::Personal, "decisions/x"));
    assert_eq!(split("conhecimento:rust/xwin"), (Layer::Knowledge, "rust/xwin"));
    assert_eq!(qualify(Layer::Personal, "decisions/x"), "pessoal:decisions/x");
    assert_eq!(qualify(Layer::Project, "decisions/x"), "decisions/x");
    assert_eq!(Layer::parse("projeto"), Some(Layer::Project));
    assert_eq!(Layer::parse("pessoal"), Some(Layer::Personal));
    assert_eq!(Layer::parse("conhecimento"), Some(Layer::Knowledge));
    assert_eq!(Layer::parse("equipe"), None);
    for layer in [Layer::Project, Layer::Personal, Layer::Knowledge] {
        assert_eq!(Layer::parse(layer.name()), Some(layer));
    }
    let personal = Layer::Personal.id().expect("ID da camada Pessoal");
    assert_eq!(personal.len(), 64);
    assert_ne!(Some(personal), Layer::Knowledge.id());
    assert_eq!(Layer::Project.id(), None);
    assert!(valid_qualified("pessoal:decisions/x"));
    assert!(!valid_qualified("decisions/x"));
    assert!(!valid_qualified("pessoal:../x"));
}

#[test]
fn empty_layer_reads_without_creating_and_writes_in_reserved_folder() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let store = open(root, Layer::Personal).expect("camada Pessoal");
    assert!(current_notes(&store).unwrap().is_empty());
    assert!(!root.join("private/_pessoal").exists());
    assert!(matches!(open(root, Layer::Project), Err(Error::Invalid)));

    let saved = store.save(draft(None, "Sem emojis", "Nunca usar emojis.")).unwrap();
    assert_eq!(saved.id, "decisions/sem-emojis");
    assert!(root.join("private/_pessoal/decisions/sem-emojis.md").is_file());
    let projects = crate::project::list_projects(root).unwrap();
    let listed = projects.iter().find(|p| p.dir.ends_with("_pessoal")).expect("camada listada");
    assert_eq!(Some(listed.id.clone()), Layer::Personal.id());
    assert_eq!(listed.label, "Pessoal");
}

#[test]
fn knowledge_notes_live_under_their_topic() {
    let temp = tempfile::tempdir().unwrap();
    let store = open(temp.path(), Layer::Knowledge).unwrap();
    store.save(draft(Some("rust/cargo-xwin"), "cargo xwin", "Compila para Windows.")).unwrap();
    store.save(draft(Some("rust/perfis"), "Perfis", "fat no dist.")).unwrap();
    store.save(draft(Some("kubectl/contexto"), "Contexto", "Use --context.")).unwrap();
    let mut ids: Vec<String> = current_notes(&store).unwrap().into_iter().map(|n| n.id).collect();
    ids.sort();
    assert_eq!(ids, ["kubectl/contexto", "rust/cargo-xwin", "rust/perfis"]);
    for topic in ["rust", "kubectl", "geral", "a-b-1"] {
        assert!(valid_topic(topic), "{topic}");
    }
    for topic in ["", "Rust", "linguagem/rust", "inbox", "sessions", "decisions", "notes", "index", "log", "con"] {
        assert!(!valid_topic(topic), "{topic}");
    }
}

#[test]
fn project_labelled_pessoal_does_not_take_the_layer_folder() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = crate::project::open_store_with_label(root, &"a".repeat(64), Some("Pessoal")).unwrap();
    project.save(draft(None, "Projeto", "Nota do projeto.")).unwrap();
    let layer = open(root, Layer::Personal).unwrap();
    layer.save(draft(None, "Camada", "Nota da camada.")).unwrap();
    assert!(root.join("private/_pessoal/decisions/camada.md").is_file());
    assert!(!root.join("private/_pessoal/decisions/projeto.md").exists());
}

#[test]
fn a_failing_layer_warns_again_only_when_its_reason_changes() {
    let temp = tempfile::tempdir().unwrap();
    let (root, other) = (temp.path().join("a"), temp.path().join("b"));
    let down = Some(&Error::Unavailable);
    assert!(reason_changed(Layer::Personal, &root, down));
    assert!(!reason_changed(Layer::Personal, &root, down));
    // Outra camada ou outra memória tem o próprio aviso.
    assert!(reason_changed(Layer::Knowledge, &root, down));
    assert!(reason_changed(Layer::Personal, &other, down));
    assert!(reason_changed(Layer::Personal, &root, Some(&Error::Invalid)));
    // Voltou a ler: a próxima falha é novidade.
    assert_eq!(or_left_out(Layer::Personal, &root, Ok(1)), Some(1));
    assert_eq!(or_left_out::<()>(Layer::Personal, &root, Err(Error::Invalid)), None);
    assert!(!reason_changed(Layer::Personal, &root, Some(&Error::Invalid)));
}

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
}

#[test]
fn topics_come_from_git_root_and_first_level_folders() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    touch(&repo.join("crates/Cargo.toml"));
    touch(&repo.join("package.json"));
    touch(&repo.join("deep/a/b/go.mod"));
    let found = detect_topics(&repo);
    assert_eq!(found, BTreeSet::from(["geral".into(), "rust".into(), "typescript".into()]));

    let delphi = temp.path().join("delphi");
    touch(&delphi.join("Units/uMain.pas"));
    touch(&delphi.join("Projeto.dpr"));
    assert!(detect_topics(&delphi).contains("delphi"));
    assert!(detect_topics(&delphi.join("Units")).contains("geral"));
}

#[test]
fn topics_from_a_subfolder_use_the_repository_root() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    touch(&repo.join("crates/Cargo.toml"));
    assert!(detect_topics(&repo.join("crates")).contains("rust"));
}

#[test]
fn links_leaving_the_store_resolve_only_to_layers() {
    let temp = tempfile::tempdir().unwrap();
    let project = crate::project::open_store_with_label(temp.path(), &"b".repeat(64), Some("App")).unwrap();
    let body = "Segue [regra](../../_pessoal/decisions/sem-emojis.md), [rust](../../_conhecimento/rust/xwin.md), \
                [outro](../../outro/decisions/y.md) e [local](../notes/z.md).";
    let saved = project.save(draft(None, "Decisão", body)).unwrap();
    let links = project.read_hit(&saved.id).unwrap().note.links;
    assert_eq!(
        links,
        vec!["conhecimento:rust/xwin", "notes/z", "pessoal:decisions/sem-emojis"]
    );
}
