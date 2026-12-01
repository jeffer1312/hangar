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
