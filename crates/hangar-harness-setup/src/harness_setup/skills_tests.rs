use super::*;

fn skill(path: &Path) -> PathBuf {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("SKILL.md"), "fixture").unwrap();
    path.to_path_buf()
}

fn dir_link(source: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(source, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(source, link).unwrap();
}

/// No Windows o rename não substitui o atalho de pasta: a troca e a poda removem o antigo antes.
#[test]
fn a_link_whose_source_moved_is_swapped_and_the_old_source_stays() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let old = skill(&source.join("1.0.0/s"));
    let new = skill(&source.join("2.0.0/s"));
    let gone = skill(&source.join("1.0.0/gone"));
    let bridge = root.path().join("bridge");
    fs::create_dir_all(&bridge).unwrap();
    dir_link(&old, &bridge.join("s"));
    dir_link(&gone, &bridge.join("gone"));
    let sources = BTreeMap::from([("s".to_owned(), new.clone())]);
    let (stats, failures) = rebuild_one(&bridge, &sources, &[source.clone()], false).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!((&stats["trocados"], &stats["removidos"]), (&json!(1), &json!(1)), "{stats}");
    assert_eq!(fs::read_link(bridge.join("s")).unwrap(), new);
    assert!(fs::symlink_metadata(bridge.join("gone")).is_err());
    assert!(old.join("SKILL.md").is_file() && gone.join("SKILL.md").is_file(), "o destino antigo fica");
}

/// Uma skill que não liga não para as outras e sai contada.
#[test]
fn one_skill_that_fails_does_not_stop_the_others() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let a = skill(&source.join("a"));
    let c = skill(&source.join("c"));
    let bridge = root.path().join("bridge");
    fs::create_dir_all(&bridge).unwrap();
    // O sistema recusa criar atalho para caminho com NUL: só essa skill falha.
    let sources = BTreeMap::from([
        ("a".to_owned(), a.clone()),
        ("b".to_owned(), source.join("b\0")),
        ("c".to_owned(), c.clone()),
    ]);
    let (stats, failures) = rebuild_one(&bridge, &sources, &[source.clone()], false).unwrap();
    assert_eq!(failures.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["b"]);
    assert_eq!((&stats["criados"], &stats["erro"]), (&json!(2), &json!(1)), "{stats}");
    assert_eq!(fs::read_link(bridge.join("a")).unwrap(), a);
    assert_eq!(fs::read_link(bridge.join("c")).unwrap(), c);
    assert!(fs::symlink_metadata(bridge.join("b")).is_err());
}

fn write_registry(home: &Path, plugins: &[(&str, &Path)]) {
    let entries: serde_json::Map<String, Value> = plugins
        .iter()
        .map(|(id, path)| ((*id).to_owned(), json!([{"scope": "user", "installPath": path}])))
        .collect();
    fs::create_dir_all(home.join(".claude/plugins")).unwrap();
    fs::write(home.join(".claude/plugins/installed_plugins.json"), json!({"plugins": entries}).to_string()).unwrap();
}

fn names(bridge: &Path) -> Vec<String> {
    children(bridge)
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

/// A cópia do PPC no cliente: a marca e as skills que ela já traz.
fn mark_ppc_copy(copy: &Path, skills: &[&str]) {
    for name in skills {
        skill(&copy.join("skills").join(name));
    }
    fs::write(copy.join(".pmedico-copia.json"), "{}").unwrap();
}

/// Uma casa com a skill pessoal, uma do plugin pmedico e uma de outro plugin, e as pastas das três pontes.
fn ppc_home() -> (tempfile::TempDir, AccountEnvironment, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let env = AccountEnvironment::from_pairs([("HOME", h.to_string_lossy().to_string()), ("PATH", String::new())]);
    let repo = h.join("repo");
    fs::create_dir_all(&repo).unwrap();
    skill(&h.join(".claude/skills/pessoal"));
    let pmedico = h.join(".claude/plugins/cache/pmedico-marketplace/pmedico/abc");
    let other = h.join(".claude/plugins/cache/m/outro/1.0.0");
    skill(&pmedico.join("skills/help"));
    skill(&pmedico.join("skills/nova"));
    skill(&other.join("skills/glab-outro"));
    write_registry(h, &[("pmedico@pmedico-marketplace", &pmedico), ("outro@m", &other)]);
    fs::create_dir_all(agy_bridge(h)).unwrap();
    fs::create_dir_all(h.join(".kimi-code")).unwrap();
    fs::create_dir_all(h.join(".pi/agent")).unwrap();
    (home, env, repo)
}

/// O atalho antigo sai sem apagar o destino, e a ponte do Pi não muda.
#[test]
fn the_ppc_copy_keeps_the_pmedico_skills_out_of_the_agy_and_kimi_bridges() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    // Atalho de uma passada anterior, de quando a ponte ainda levava o pmedico.
    let old = h.join(".claude/plugins/cache/pmedico-marketplace/pmedico/abc/skills/help");
    dir_link(&old, &agy_bridge(h).join("help"));
    // A cópia ainda não tem a skill `nova`, que o plugin acabou de ganhar.
    for copy in [".gemini/config/plugins/pmedico", ".kimi-code/plugins/managed/pmedico"] {
        mark_ppc_copy(&h.join(copy), &["help"]);
    }
    let report = rebuild_report(&env, &repo, false);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "nova", "pessoal"]);
    assert_eq!(names(&h.join(".kimi-code/skills-bridge")), ["glab-outro", "nova", "pessoal"]);
    assert_eq!(names(&h.join(".pi/agent/skills-bridge")), ["glab-outro", "help", "nova", "pessoal"]);
    assert!(old.join("SKILL.md").is_file(), "o destino do atalho fica");
}

/// Desligado, o plugin continua instalado no Claude: a skill dele sai das pontes e a de origem fica.
#[test]
fn a_plugin_that_is_off_leaves_the_bridges_even_installed() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    skill(&h.join(".claude/plugins/marketplaces/m/skills/da-loja"));
    let bridge = h.join(".kimi-code/skills-bridge");
    let rebuilt = |settings: Value| {
        fs::write(h.join(".claude/settings.json"), settings.to_string()).unwrap();
        let report = rebuild_report(&env, &repo, false);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        names(&bridge)
    };
    let all = ["da-loja", "glab-outro", "help", "nova", "pessoal"];
    assert_eq!(rebuilt(json!({})), all, "sem a lista, vale o que está instalado");
    assert_eq!(rebuilt(json!({"enabledPlugins": {"outro@m": true}})), ["da-loja", "glab-outro", "pessoal"]);
    assert_eq!(rebuilt(json!({"enabledPlugins": {"outro@m": false}})), ["pessoal"]);
    assert!(h.join(".claude/plugins/cache/m/outro/1.0.0/skills/glab-outro/SKILL.md").is_file());
    // Ilegível não é desligado: as pontes ficam como estavam.
    fs::write(h.join(".claude/settings.json"), "{quebrado").unwrap();
    assert!(sources(&env, &repo).is_err());
}

#[test]
fn a_plugin_only_a_project_installed_stays_until_it_is_turned_off() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    let path = h.join(".claude/plugins/cache/m/outro/1.0.0");
    let registry = json!({"plugins": {"outro@m": [{"scope": "project", "installPath": path}]}});
    fs::write(h.join(".claude/plugins/installed_plugins.json"), registry.to_string()).unwrap();
    for (enabled, stays) in [(json!({}), true), (json!({"outro@m": false}), false)] {
        fs::write(h.join(".claude/settings.json"), json!({"enabledPlugins": enabled}).to_string()).unwrap();
        assert_eq!(sources(&env, &repo).unwrap().contains_key("glab-outro"), stays);
    }
}

#[test]
fn without_the_ppc_copy_the_pmedico_skills_stay_in_the_bridges() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    let report = rebuild_report(&env, &repo, false);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "help", "nova", "pessoal"]);
    assert_eq!(names(&h.join(".kimi-code/skills-bridge")), ["glab-outro", "help", "nova", "pessoal"]);
}

#[test]
fn the_agy_repair_respects_the_ppc_copy() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    mark_ppc_copy(&h.join(".gemini/config/plugins/pmedico"), &["help", "nova"]);
    rebuild_agy(&env, &repo).unwrap();
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "pessoal"]);
}

#[test]
fn a_skill_the_ppc_copy_has_leaves_the_bridge_whatever_source_won_the_name() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    // Fonte pessoal com o mesmo nome de uma skill do pmedico: ela vence a do plugin na varredura.
    skill(&h.join(".claude/skills/help"));
    mark_ppc_copy(&h.join(".gemini/config/plugins/pmedico"), &["help", "nova"]);
    rebuild_agy(&env, &repo).unwrap();
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "pessoal"]);
}
