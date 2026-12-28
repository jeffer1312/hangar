//! A pasta em que o processo da sessão sem terminal sobe.
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::protocol::RuntimeError;

/// A pasta gravada no sidecar. Apagada, a de onde a worktree da sessão saiu: o `--resume` acha a
/// conversa em qualquer pasta e continua gravando no mesmo arquivo. Sem as duas a recusa é `launch_*`
/// (definitiva): tentar de novo não traz a pasta de volta. Erro de leitura que não é ausência pode passar
/// (montagem de rede caída) e fica fora do `launch_*`, para a religação tentar de novo. `allowed` diz se a sessão pode
/// subir na origem achada; `false` é a mesma recusa de quem não tem origem. Bloqueante.
pub fn resolve(home: &Path, meta: &Value, allowed: impl FnOnce(&Path) -> Result<bool, RuntimeError>) -> Result<PathBuf, RuntimeError> {
    let cwd = meta["cwd"].as_str().filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| RuntimeError::new("launch_cwd", "o arquivo da sessão não diz a pasta dela"))?;
    match std::fs::metadata(cwd) {
        Ok(found) if found.is_dir() => {
            if let Some(key) = meta["key"].as_str() { crate::session_open::record::recheck_origin(home, key, cwd); }
            return Ok(cwd.into());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Err(RuntimeError::new("launch_cwd_not_dir", &format!("o caminho da sessão não é uma pasta: {cwd}"))),
        Err(error) => return Err(RuntimeError::new("session_cwd_unreadable",
            &format!("a pasta da sessão não pôde ser aberta ({:?}): {cwd}", error.kind()))),
    }
    let spec = meta["key"].as_str().and_then(|key| crate::session_open::record::read(home, key).ok().flatten());
    let by_hand = spec.as_ref().filter(|spec| spec.cwd == cwd).and_then(|spec| spec.cwd_origin.clone())
        .filter(|origin| Path::new(origin).is_dir());
    let worktree = spec.and_then(|spec| spec.worktree);
    let origin = meta["worktree_origin"].as_str().filter(|origin| !origin.is_empty()).map(str::to_owned)
        .or_else(|| worktree.as_ref().and_then(|w| w.origin.clone()).filter(|origin| !origin.is_empty()))
        .or(by_hand)
        .or_else(|| recovered_origin(home, cwd, worktree.as_ref().and_then(|w| w.base.as_deref())));
    let Some(origin) = origin.as_deref().filter(|origin| Path::new(origin).is_dir()) else {
        let detail = match origin {
            Some(origin) => format!("a pasta da sessão foi apagada: {cwd}; a de origem também não existe: {origin}"),
            None => format!("a pasta da sessão foi apagada: {cwd}"),
        };
        return Err(RuntimeError::new("launch_cwd_missing", &detail));
    };
    if !allowed(Path::new(origin))? {
        return Err(RuntimeError::new("launch_cwd_missing", &format!("a pasta da sessão foi apagada: {cwd}; a de origem fica fora da pasta do convidado")));
    }
    tracing::warn!(session = meta["name"].as_str().unwrap_or_default(), code = "launch_cwd_moved", gone = cwd, origin,
        "a worktree da sessão foi apagada; o processo sobe na pasta de onde ela saiu");
    Ok(origin.into())
}

/// Sem origem gravada: o registro de remoções do Hangar, o repositório que ainda lista a worktree e, só
/// para a pasta no formato `<pasta de worktrees>/<repo>/<nome>`, o único repositório de mesmo nome que as
/// outras sessões usam e que conhece a `base` da worktree. Dois de mesmo nome não escolhem nada.
fn recovered_origin(home: &Path, cwd: &str, base: Option<&str>) -> Option<String> {
    use hangar_workspace::worktrees;
    if let Some(main) = worktrees::removed_at(&home.join(".hangar/worktrees-removidas.json")).remove(cwd).filter(|main| !main.is_empty()) {
        return Some(main);
    }
    let main = worktrees::main_of_missing(cwd);
    if main != cwd { return Some(main); }
    let location = hangar_workspace::worktree_settings::WorktreeSettings::load_at(&home.join(".hangar/worktree-settings.json"))
        .and_then(|settings| settings.location_path(home)).ok()?;
    let parent = worktrees::normpath(Path::new(cwd)).parent()?.to_owned();
    if parent.parent() != Some(location.as_path()) { return None; }
    let name = parent.file_name()?;
    let found: std::collections::BTreeSet<String> = crate::session_open::record::all(home).into_iter()
        .filter_map(|spec| match spec.worktree {
            Some(worktree) => worktree.origin,
            None => Path::new(&spec.cwd).join(".git").is_dir().then_some(spec.cwd),
        })
        .filter(|repo| Path::new(repo).file_name() == Some(name) && Path::new(repo).is_dir())
        .filter(|repo| base.is_none_or(|base| knows(repo, base)))
        .collect();
    if found.len() != 1 { return None; }
    found.into_iter().next()
}

/// O repositório resolve a referência para um commit.
fn knows(repo: &str, reference: &str) -> bool {
    hangar_workspace::git::command(Path::new(repo), &["rev-parse", "--verify", "--quiet", &format!("{reference}^{{commit}}")])
        .is_ok_and(|out| out.code == 0)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::RuntimeError;
    use crate::session_open::record;

    fn resolve(home: &Path, meta: &Value) -> Result<std::path::PathBuf, RuntimeError> { super::resolve(home, meta, |_| Ok(true)) }

    fn nowhere() -> tempfile::TempDir { tempfile::tempdir().unwrap() }

    /// O registro da sessão `key` com a pasta `cwd` e a worktree pedida.
    fn spec(home: &Path, key: &str, cwd: &Path, worktree: Value) {
        let spec = json!({"version": hangar_session_open_policy::SPEC_VERSION, "key": key, "name": "s", "cwd": cwd, "provider": "claude",
            "surface": "terminal", "account": {"kind": "default"}, "account_source": "default", "model": null, "effort": null,
            "service_tier": null, "permission_mode": "acceptEdits", "subagent_model": null, "customizations": null, "jev": false,
            "read_only": false, "worktree": worktree, "creator": null, "created_at": 1.0});
        std::fs::create_dir_all(record::dir(home)).unwrap();
        std::fs::write(record::dir(home).join(format!("{key}.json")), spec.to_string()).unwrap();
    }

    fn repo(path: &Path) -> &Path {
        std::fs::create_dir_all(path.join(".git")).unwrap();
        path
    }

    /// Aberta antes do `worktree_origin` no sidecar: a origem vem do spec, senão do registro de remoções do Hangar.
    #[test]
    fn an_old_session_takes_the_origin_from_its_spec_or_the_removal_record() {
        let home = tempfile::tempdir().unwrap();
        let origin = repo(&home.path().join("repos/app")).to_owned();
        let gone = home.path().join("soltas/app/PM-1");
        let key = "a1".repeat(16);
        spec(home.path(), &key, &gone, json!({"branch": "PM-1", "new_branch": true, "base": null, "path": gone, "origin": origin}));
        assert_eq!(resolve(home.path(), &json!({"cwd": gone, "key": key})).unwrap(), origin);

        let home = tempfile::tempdir().unwrap();
        let origin = repo(&home.path().join("repos/app")).to_owned();
        let gone = home.path().join("soltas/app/PM-2");
        std::fs::create_dir_all(home.path().join(".hangar")).unwrap();
        std::fs::write(home.path().join(".hangar/worktrees-removidas.json"), json!({gone.to_str().unwrap(): origin}).to_string()).unwrap();
        assert_eq!(resolve(home.path(), &json!({"cwd": gone, "key": "b2".repeat(16)})).unwrap(), origin);
    }

    /// Worktree do Hangar (`<pasta de worktrees>/<repo>/<nome>`) apagada fora dele: o único repositório de mesmo nome
    /// que as outras sessões usam. Dois de mesmo nome, ou pasta fora desse formato, continuam sem origem.
    #[test]
    fn the_only_repo_of_the_same_name_other_sessions_use_is_the_origin() {
        let home = tempfile::tempdir().unwrap();
        let origin = repo(&home.path().join("projetos/app")).to_owned();
        spec(home.path(), &"c3".repeat(16), &origin, Value::Null);
        spec(home.path(), &"c4".repeat(16), &home.path().join("projetos/outro"), Value::Null);
        let gone = home.path().join(".hangar/worktrees/app/PM-3");
        let meta = json!({"cwd": gone, "key": "c5".repeat(16)});
        assert_eq!(resolve(home.path(), &meta).unwrap(), origin);

        let elsewhere = home.path().join("soltas/app/PM-3");
        assert_eq!(resolve(home.path(), &json!({"cwd": elsewhere})).unwrap_err().code, "launch_cwd_missing", "fora da pasta de worktrees");

        // Com a `base` gravada, o candidato que não a conhece não serve.
        spec(home.path(), &"c7".repeat(16), &gone, json!({"branch": "PM-3", "new_branch": true, "base": "origin/develop", "path": gone}));
        let based = json!({"cwd": gone, "key": "c7".repeat(16)});
        assert_eq!(resolve(home.path(), &based).unwrap_err().code, "launch_cwd_missing", "candidato sem a base");
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&origin)
            .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").status().unwrap().success(), "{args:?}");
        std::fs::remove_dir_all(origin.join(".git")).unwrap();
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"]);
        git(&["update-ref", "refs/remotes/origin/develop", "HEAD"]);
        assert_eq!(resolve(home.path(), &based).unwrap(), origin, "o candidato que conhece a base");

        let twin = repo(&home.path().join("copia/app")).to_owned();
        spec(home.path(), &"c6".repeat(16), &twin, Value::Null);
        assert_eq!(resolve(home.path(), &meta).unwrap_err().code, "launch_cwd_missing", "dois repositórios de mesmo nome: nada se chuta");
    }

    /// Na subida, a sessão antiga cuja worktree ainda existe ganha a origem lida do git dela; a apagada fica como está.
    #[test]
    fn startup_records_the_origin_of_a_worktree_still_on_disk() {
        let home = tempfile::tempdir().unwrap();
        let main = repo(&home.path().join("projetos/app")).to_owned();
        std::fs::create_dir_all(main.join(".git/worktrees/PM-4")).unwrap();
        let tree = home.path().join(".hangar/worktrees/app/PM-4");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/PM-4").display())).unwrap();
        let (alive, gone) = ("d4".repeat(16), "d5".repeat(16));
        spec(home.path(), &alive, &tree, json!({"branch": "PM-4", "new_branch": true, "base": null, "path": tree}));
        let missing = home.path().join(".hangar/worktrees/app/PM-5");
        spec(home.path(), &gone, &missing, json!({"branch": "PM-5", "new_branch": true, "base": null, "path": missing}));
        assert_eq!(record::fill_worktree_origins(home.path()), 1);
        let origin = |key: &str| record::read(home.path(), key).unwrap().unwrap().worktree.unwrap().origin;
        assert_eq!(origin(&alive).as_deref().map(Path::new), Some(main.as_path()));
        assert_eq!(origin(&gone), None);
    }

    /// Worktree criada à mão: a origem fica no registro ao abrir a sessão, ou na subida para a que já estava
    /// aberta, sobrevive à regravação com a pasta já apagada e é onde o processo sobe.
    #[test]
    fn a_worktree_made_by_hand_goes_back_to_its_repo() {
        let home = tempfile::tempdir().unwrap();
        let main = repo(&home.path().join("projetos/app")).to_owned();
        let tree = home.path().join("tmp/app-PM-6");
        std::fs::create_dir_all(main.join(".git/worktrees/PM-6")).unwrap();
        for at_startup in [false, true] {
            std::fs::write(main.join(".git/worktrees/PM-6/gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
            std::fs::create_dir_all(&tree).unwrap();
            std::fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/PM-6").display())).unwrap();
            let key = if at_startup { "e6" } else { "e7" }.repeat(16);
            spec(home.path(), &key, &tree, Value::Null);
            let opened = record::read(home.path(), &key).unwrap().unwrap();
            if at_startup { assert_eq!(record::fill_worktree_origins(home.path()), 1); } else { record::write(home.path(), &opened).unwrap(); }
            // `git worktree remove`: some a pasta e o repositório deixa de listá-la.
            std::fs::remove_dir_all(&tree).unwrap();
            std::fs::remove_file(main.join(".git/worktrees/PM-6/gitdir")).unwrap();
            record::write(home.path(), &opened).unwrap();
            assert_eq!(resolve(home.path(), &json!({"cwd": tree, "key": key})).unwrap(), main, "na subida: {at_startup}");
        }
    }

    /// O ponteiro `.git` sozinho não prova nada: um convidado o escreve na pasta dele apontando para o repositório do dono.
    #[test]
    fn a_folder_the_repo_does_not_list_gets_no_origin() {
        let home = tempfile::tempdir().unwrap();
        let main = repo(&home.path().join("dono/app")).to_owned();
        std::fs::create_dir_all(main.join(".git/worktrees/x")).unwrap();
        let fake = home.path().join("convidado/x");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(fake.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/x").display())).unwrap();
        let key = "e8".repeat(16);
        spec(home.path(), &key, &fake, Value::Null);
        record::write(home.path(), &record::read(home.path(), &key).unwrap().unwrap()).unwrap();
        assert_eq!(record::fill_worktree_origins(home.path()), 0);
        std::fs::remove_dir_all(&fake).unwrap();
        assert_eq!(resolve(home.path(), &json!({"cwd": fake, "key": key})).unwrap_err().code, "launch_cwd_missing");
    }

    /// Outra pasta no lugar da worktree não herda a origem dela.
    #[test]
    fn a_new_folder_at_the_same_path_drops_the_old_origin() {
        let home = tempfile::tempdir().unwrap();
        let main = repo(&home.path().join("projetos/app")).to_owned();
        let cwd = home.path().join("tmp/app");
        std::fs::create_dir_all(&cwd).unwrap();
        let key = "e9".repeat(16);
        spec(home.path(), &key, &cwd, Value::Null);
        let mut opened = record::read(home.path(), &key).unwrap().unwrap();
        opened.cwd_origin = Some(main.to_str().unwrap().into());
        std::fs::write(record::dir(home.path()).join(format!("{key}.json")), serde_json::to_vec(&opened).unwrap()).unwrap();
        record::write(home.path(), &opened).unwrap();
        assert_eq!(record::read(home.path(), &key).unwrap().unwrap().cwd_origin, None);

        // A religação sobe na pasta nova sem regravar o registro: a origem cai ali mesmo.
        std::fs::write(record::dir(home.path()).join(format!("{key}.json")), serde_json::to_vec(&opened).unwrap()).unwrap();
        let meta = json!({"cwd": cwd, "key": key});
        assert_eq!(resolve(home.path(), &meta).unwrap(), cwd);
        std::fs::remove_dir_all(&cwd).unwrap();
        assert_eq!(resolve(home.path(), &meta).unwrap_err().code, "launch_cwd_missing");
    }

    /// Metadados do git ilegíveis não desmentem a origem: ela fica para quando a worktree sumir.
    #[test]
    fn an_unreadable_git_keeps_the_recorded_origin() {
        let home = tempfile::tempdir().unwrap();
        let main = repo(&home.path().join("projetos/app")).to_owned();
        let (tree, admin) = (home.path().join("tmp/app-PM-7"), main.join(".git/worktrees/PM-7"));
        for dir in [&tree, &admin] { std::fs::create_dir_all(dir).unwrap(); }
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        std::fs::write(admin.join("gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
        let key = "ea".repeat(16);
        spec(home.path(), &key, &tree, Value::Null);
        let opened = record::read(home.path(), &key).unwrap().unwrap();
        record::write(home.path(), &opened).unwrap();
        // Uma pasta no lugar do arquivo: a leitura falha sem ser por ausência, em qualquer sistema e usuário.
        std::fs::remove_file(admin.join("gitdir")).unwrap();
        std::fs::create_dir(admin.join("gitdir")).unwrap();
        record::write(home.path(), &opened).unwrap();
        let origin = || record::read(home.path(), &key).unwrap().unwrap().cwd_origin;
        assert_eq!(origin().as_deref().map(Path::new), Some(main.as_path()));

        // O repositório fora do ar (disco desmontado) também não desmente.
        std::fs::rename(main.parent().unwrap(), home.path().join("desmontado")).unwrap();
        assert_eq!(resolve(home.path(), &json!({"cwd": tree, "key": key})).unwrap(), tree);
        assert_eq!(origin().as_deref().map(Path::new), Some(main.as_path()));
    }

    /// Registro ilegível com a worktree já apagada: vale a origem que o spec recebido trouxe.
    #[test]
    fn an_unreadable_record_keeps_the_origin_of_the_given_spec() {
        let home = tempfile::tempdir().unwrap();
        let main = repo(&home.path().join("projetos/app")).to_owned();
        let gone = home.path().join("tmp/app-PM-8");
        let key = "eb".repeat(16);
        spec(home.path(), &key, &gone, Value::Null);
        let mut opened = record::read(home.path(), &key).unwrap().unwrap();
        opened.cwd_origin = Some(main.to_str().unwrap().into());
        std::fs::write(record::dir(home.path()).join(format!("{key}.json")), "{torto").unwrap();
        record::write(home.path(), &opened).unwrap();
        assert_eq!(resolve(home.path(), &json!({"cwd": gone, "key": key})).unwrap(), main);
    }

    #[test]
    fn an_existing_folder_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let origin = tempfile::tempdir().unwrap();
        let meta = json!({"cwd": dir.path(), "worktree_origin": origin.path()});
        assert_eq!(resolve(nowhere().path(), &meta).unwrap(), dir.path());
    }

    #[test]
    fn a_deleted_worktree_goes_back_to_where_it_came_from() {
        let origin = tempfile::tempdir().unwrap();
        let meta = json!({"cwd": origin.path().join("apagada"), "worktree_origin": origin.path()});
        assert_eq!(resolve(nowhere().path(), &meta).unwrap(), origin.path());
    }

    #[test]
    fn a_deleted_folder_without_origin_is_a_final_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("apagada");
        for meta in [json!({"cwd": gone}), json!({"cwd": gone, "worktree_origin": dir.path().join("tambem-apagada")})] {
            let error = resolve(nowhere().path(), &meta).unwrap_err();
            assert_eq!(error.code, "launch_cwd_missing");
            assert!(error.message.contains(gone.to_str().unwrap()), "{}", error.message);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_folder_is_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("trancada");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = resolve(nowhere().path(), &json!({"cwd": locked.join("sessao"), "worktree_origin": dir.path()}));
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        let error = result.unwrap_err();
        assert_eq!(error.code, "session_cwd_unreadable", "{}", error.message);
    }
}
