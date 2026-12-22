use std::fs;
use std::path::{Path, PathBuf};

use super::resolve;
use crate::Error;

fn folder(base: &Path, relative: &str) -> PathBuf {
    let path = base.join(relative.split('/').collect::<PathBuf>());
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

    let note = folder(root, &format!("private/{shared}")).join("nota.md");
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

#[test]
fn readable_bundle_is_found_by_its_metadata_when_the_registry_lost_it() {
    use super::{list_projects, open_store_with_label, project_dir};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = crate::fingerprint(b"perdido");
    let meta = folder(root, "private/meu-app/.hangar");
    fs::write(
        meta.join("project.json"),
        format!(r#"{{"id":"{id}","label":"meu-app"}}"#),
    )
    .unwrap();
    assert_eq!(list_projects(root).unwrap()[0].id, id);
    let expected = root.join("private/meu-app");
    assert_eq!(project_dir(root, &id, None).unwrap(), expected);
    // Com rótulo, o mesmo projeto não ganha uma segunda pasta.
    let store = open_store_with_label(root, &id, Some("meu-app")).unwrap();
    assert_eq!(store.path(), expected.as_path());
}

#[test]
fn unreadable_bundle_metadata_blocks_allocating_another_folder() {
    let temp = tempfile::tempdir().unwrap();
    let private = temp.path().join("private");
    // Diretório no lugar do arquivo: a leitura falha sem depender de permissão.
    fs::create_dir_all(private.join("meu-app/.hangar/project.json")).unwrap();
    let id = crate::fingerprint(b"ilegivel");
    assert!(super::resolve_project_location(&private, &id, Some("outro-app"), None).is_err());
    assert!(!private.join("outro-app").exists());
    assert!(!private.join(super::PROJECTS_REGISTRY).exists());
}

#[test]
fn an_unreadable_folder_with_a_known_owner_never_blocks_another_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let private = root.join("private");
    let layer = crate::layer::open(root, crate::layer::Layer::Personal).unwrap();
    fs::create_dir_all(layer.path().join(".hangar/project.json")).unwrap();
    let id = crate::fingerprint(b"vizinho");
    // A pasta antiga, sem entrada no registro, abre onde está; a nova nasce.
    folder(root, &format!("private/{id}"));
    assert_eq!(super::project_dir(root, &id, None).unwrap(), private.join(&id));
    let fresh = crate::fingerprint(b"novo");
    let (dir, _) = super::resolve_project_location(&private, &fresh, Some("novo-app"), None).unwrap();
    assert_eq!(dir, private.join("novo-app"));
}

#[test]
fn global_index_lists_a_project_once_its_folder_exists() {
    let temp = tempfile::tempdir().unwrap();
    let private = temp.path().join("private");
    let id = crate::fingerprint(b"novo");
    let (dir, _) = super::resolve_project_location(&private, &id, Some("novo-app"), None).unwrap();
    let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
    let link = format!("]({name}/index.md)");
    assert!(!fs::read_to_string(private.join("index.md")).unwrap().contains(&link));
    fs::create_dir(&dir).unwrap();
    super::resolve_project_location(&private, &id, Some("novo-app"), None).unwrap();
    assert!(fs::read_to_string(private.join("index.md")).unwrap().contains(&link));
}

#[test]
fn an_unreadable_registry_is_kept_aside_and_stops_no_project() {
    use super::{PROJECTS_REGISTRY, copy_registry_aside, project_dir, resolve_project_location};

    let (known, kept) = (crate::fingerprint(b"conhecido"), crate::fingerprint(b"mantido"));
    let one_bad = format!(r#"{{"{kept}":{{"dir":"mantido","label":"Mantido"}},"{known}":{{"dir":7}}}}"#);
    for (broken, survives) in [("{quebrado", false), (one_bad.as_str(), true)] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let private = root.join("private");
        let meta = folder(root, "private/meu-app/.hangar");
        fs::write(meta.join("project.json"), format!(r#"{{"id":"{known}","label":"meu-app"}}"#)).unwrap();
        fs::write(private.join(PROJECTS_REGISTRY), broken).unwrap();
        // Queda entre guardar a cópia e gravar o novo: o registro segue no lugar.
        copy_registry_aside(&private.join(PROJECTS_REGISTRY)).unwrap();
        assert_eq!(fs::read_to_string(private.join(PROJECTS_REGISTRY)).unwrap(), broken);

        let fresh = crate::fingerprint(b"novo");
        let (dir, _) = resolve_project_location(&private, &fresh, Some("novo-app"), None).unwrap();
        assert_eq!(dir, private.join("novo-app"));
        assert_eq!(project_dir(root, &known, None).unwrap(), private.join("meu-app"));

        let aside: Vec<PathBuf> = fs::read_dir(&private)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.file_name().unwrap().to_string_lossy().contains(".unreadable-"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(fs::read_to_string(&aside[0]).unwrap(), broken);
        let ids = super::registered(&private).unwrap();
        assert!(ids.contains(&fresh) && ids.contains(&known));
        assert_eq!(ids.contains(&kept), survives);
    }
}

#[test]
fn fallback_label_cuts_a_non_ascii_id_by_character() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let hex = crate::fingerprint(b"meta");
    let meta = folder(root, &format!("private/{hex}/.hangar"));
    fs::write(meta.join("project.json"), r#"{"id":"1234567á9"}"#).unwrap();
    assert_eq!(
        super::list_projects(root).unwrap()[0].label,
        "Projeto 1234567á"
    );
}

#[test]
fn opening_records_the_project_folder_and_keeps_it_while_it_exists() {
    use super::{list_projects, open_store};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let work = folder(root, "trabalho/app");
    let other = folder(root, "trabalho/outra");
    let id = resolve(root, &work).unwrap();
    fs::create_dir_all(open_store(root, &id, Some(&work)).unwrap().path()).unwrap();
    let path_of = |id: &str| {
        list_projects(root)
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .path
    };
    let shown = |dir: &Path| Some(hangar_core::account_env::display_account_path(&dir.canonicalize().unwrap()));
    let first = shown(&work);
    assert_eq!(path_of(&id), first);

    // Outra pasta que ainda existe não troca a gravada.
    open_store(root, &id, Some(&other)).unwrap();
    assert_eq!(path_of(&id), first);

    fs::remove_dir_all(&work).unwrap();
    open_store(root, &id, Some(&other)).unwrap();
    assert_eq!(path_of(&id), shown(&other));
}

#[test]
fn registry_written_without_the_folder_still_lists_the_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = crate::fingerprint(b"antigo");
    folder(root, "private/antigo");
    fs::write(
        root.join("private").join(super::PROJECTS_REGISTRY),
        format!(r#"{{"{id}":{{"dir":"antigo","label":"Antigo"}}}}"#),
    )
    .unwrap();
    let listed = super::list_projects(root).unwrap();
    assert_eq!((listed[0].id.as_str(), listed[0].label.as_str()), (id.as_str(), "Antigo"));
    assert_eq!(listed[0].path, None);
}

#[test]
fn scanning_the_chosen_folders_fills_only_records_without_a_path() {
    use std::collections::BTreeMap;

    use super::{bind, fill_paths, read_registry, scan_folders, unlocated};

    let temp = tempfile::tempdir().unwrap();
    // Sem o prefixo do Windows, como as pastas escolhidas chegam.
    let root = PathBuf::from(hangar_core::account_env::display_account_path(&temp.path().canonicalize().unwrap()));
    let root = root.as_path();
    let remote = |name: &str| format!("git@git.example:time/{name}.git");
    let repo = |place: &str, name: &str| repository(root, place, &[&remote(name)]);
    let app = repo("projetos/app", "app");
    let deep = repo("projetos/grupo/time/loja", "loja");
    let known = repo("projetos/conhecido", "conhecido");
    let unknown = repo("projetos/sem-registro", "sem-registro");
    let hidden = [
        repo("projetos/node_modules/pacote", "pacote"),
        repo("projetos/target/copia", "copia"),
        repo("projetos/venv/ambiente", "ambiente"),
        repo("projetos/.oculta/repo", "oculta"),
        repo("projetos/a/b/c/fundo", "fundo"),
        repo("projetos2/vizinho", "vizinho"),
    ];
    // O repositório principal fica fora; na pasta escolhida só existe a worktree dele.
    let main = repository(root, "fora/principal", &[]);
    git(&main, &["commit", "--allow-empty", "-m", "início"]);
    git(&main, &["worktree", "add", "--detach", "../../projetos/copia-de-trabalho"]);
    fs::write(folder(root, "projetos/quebrado").join(".git"), "gitdir: ausente").unwrap();
    let recorded = folder(root, "projetos/ja-registrado");
    fs::write(recorded.join(".git"), "gitdir: ausente").unwrap();
    let shown = |dir: &Path| hangar_core::account_env::display_account_path(dir);
    // Pastas sem Git: uma do próprio registro, uma vinculada a alvo de fora e uma a alvo de dentro.
    let plain = folder(root, "projetos/anotacoes");
    let (bound, far) = (folder(root, "projetos/vinculada"), folder(root, "fora/alvo"));
    bind(root, &bound, &far).unwrap();
    let (early, near) = (folder(root, "projetos/a-vinculada"), folder(root, "projetos/alvo"));
    bind(root, &early, &near).unwrap();
    // Gravado sem `origin`; com ele o id mudou, e o registro do id novo chegou sem pasta.
    let renamed = repo("projetos/ganhou-origem", "ganhou-origem");
    let old_key = super::local_key(&renamed.canonicalize().unwrap()).unwrap();

    let id = |dir: &Path| resolve(root, dir).unwrap();
    let layer = crate::layer::Layer::Personal.id().unwrap();
    let mut registry = BTreeMap::new();
    let mut record = |id: String, name: &str, path: Option<&str>| {
        registry.insert(id, super::ProjectRecord { dir: name.into(), label: name.into(), path: path.map(str::to_owned) });
    };
    record(id(&app), "app", None);
    record(id(&deep), "loja", None);
    record(id(&main), "principal", None);
    record(id(&known), "conhecido", Some("/ja/gravada"));
    record(layer.clone(), "_pessoal", None);
    record(id(&plain), "anotacoes", None);
    record(id(&far), "alvo-de-fora", None);
    record(id(&near), "alvo", None);
    record(old_key, "ganhou-origem", Some(&shown(&renamed)));
    record(id(&renamed), "ganhou-origem-2", None);
    record(crate::fingerprint(b"registrado"), "ja-registrado", Some(&shown(&recorded)));
    for (n, dir) in hidden.iter().enumerate() {
        record(id(dir), &format!("escondido-{n}"), None);
    }
    let private = root.join("private");
    super::write_registry(&private, &registry).unwrap();

    let wanted = unlocated(root).unwrap();
    assert_eq!(wanted.ids.len(), 7 + hidden.len(), "nem a camada nem o que já tem pasta");
    // Uma pasta escolhida que sumiu aparece na falha e não impede as outras; a que o registro já
    // conhece nem chega ao Git, que a recusaria.
    let gone = root.join("sumiu");
    let scan = scan_folders(root, &[shown(&gone), shown(&root.join("projetos"))], &wanted);
    let failed: Vec<&PathBuf> = scan.failed.iter().map(|(path, _)| path).collect();
    assert_eq!(failed, [&gone, &root.join("projetos/quebrado")]);
    assert!(scan.failed.iter().all(|(_, cause)| !cause.is_empty()));
    assert!(!scan.truncated);
    fill_paths(root, &scan.paths).unwrap();

    let after = read_registry(&private).unwrap();
    assert_eq!(after.len(), registry.len());
    assert!(!after.contains_key(&id(&unknown)));
    let path = |id: &str| after[id].path.clone();
    assert_eq!(path(&id(&app)), Some(shown(&app)));
    assert_eq!(path(&id(&deep)), Some(shown(&deep)));
    assert_eq!(path(&id(&main)), Some(shown(&main)), "a worktree leva à raiz principal, como na sessão");
    assert_eq!(path(&id(&known)).as_deref(), Some("/ja/gravada"));
    assert_eq!(path(&id(&plain)), Some(shown(&plain)));
    assert_eq!(path(&id(&far)), Some(shown(&bound)));
    assert_eq!(path(&id(&near)), Some(shown(&near)), "a pasta do próprio alvo vale mais que a vinculada");
    assert_eq!(path(&id(&renamed)), Some(shown(&renamed)));
    assert_eq!(path(&layer), None);
    for dir in &hidden {
        assert_eq!(path(&id(dir)), None);
    }

    // Um registro que ganhou pasta entre a varredura e a gravação fica com a dele.
    let late = BTreeMap::from([(id(&app), "/outra".to_owned())]);
    fill_paths(root, &late).unwrap();
    assert_eq!(read_registry(&private).unwrap()[&id(&app)].path, Some(shown(&app)));
}
