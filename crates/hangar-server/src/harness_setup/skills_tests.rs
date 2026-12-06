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
    skill(&other.join("skills/glab-outro"));
    write_registry(h, &[("pmedico@pmedico-marketplace", &pmedico), ("outro@m", &other)]);
    fs::create_dir_all(agy_bridge(h)).unwrap();
    fs::create_dir_all(h.join(".kimi-code")).unwrap();
    fs::create_dir_all(h.join(".pi/agent")).unwrap();
    (home, env, repo)
}

/// Com a cópia do PPC no cliente, a ponte dele fica sem as skills do pmedico e solta o atalho antigo.
#[test]
fn the_ppc_copy_keeps_the_pmedico_skills_out_of_the_agy_and_kimi_bridges() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    // Atalho de uma passada anterior, de quando a ponte ainda levava o pmedico.
    let old = h.join(".claude/plugins/cache/pmedico-marketplace/pmedico/abc/skills/help");
    dir_link(&old, &agy_bridge(h).join("help"));
    for copy in [".gemini/config/plugins/pmedico", ".kimi-code/plugins/managed/pmedico"] {
        fs::create_dir_all(h.join(copy)).unwrap();
        fs::write(h.join(copy).join(".pmedico-copia.json"), "{}").unwrap();
    }
    let report = rebuild_report(&env, &repo, false);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "pessoal"]);
    assert_eq!(names(&h.join(".kimi-code/skills-bridge")), ["glab-outro", "pessoal"]);
    assert_eq!(names(&h.join(".pi/agent/skills-bridge")), ["glab-outro", "help", "pessoal"]);
    assert!(old.join("SKILL.md").is_file(), "o destino do atalho fica");
}

/// Sem a marca da cópia, o pmedico segue na ponte do Antigravity e do Kimi.
#[test]
fn without_the_ppc_copy_the_pmedico_skills_stay_in_the_bridges() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    let report = rebuild_report(&env, &repo, false);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "help", "pessoal"]);
    assert_eq!(names(&h.join(".kimi-code/skills-bridge")), ["glab-outro", "help", "pessoal"]);
}

/// O conserto que liga a ponte do Antigravity também respeita a cópia do PPC.
#[test]
fn the_agy_repair_respects_the_ppc_copy() {
    let (home, env, repo) = ppc_home();
    let h = home.path();
    let copy = h.join(".gemini/config/plugins/pmedico");
    fs::create_dir_all(&copy).unwrap();
    fs::write(copy.join(".pmedico-copia.json"), "{}").unwrap();
    rebuild_agy(&env, &repo).unwrap();
    assert_eq!(names(&agy_bridge(h)), ["glab-outro", "pessoal"]);
}
