use std::{collections::BTreeSet, fs, path::Path};

use hangar_codex_instructions::{Error, projects, render, toml};
use hangar_core::orq_codec::codec;
use serde_json::json;

#[test]
fn typed_toml_preserves_wide_integers_dates_and_nonfinite_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "wide = 340282366920938463463374607431768211456\ndate = 2026-11-29\ntime = 09:10:11\nwhen = 2026-11-29T09:10:11Z\nvalues = [inf, -inf, nan]\n").unwrap();
    let parsed = toml::read_typed(&path).unwrap();
    assert_eq!(
        parsed.value["wide"].to_string(),
        "340282366920938463463374607431768211456"
    );
    for (key, kind) in [("date", "date"), ("time", "time"), ("when", "datetime")] {
        assert_eq!(
            parsed.dates.get(&vec![key.into()]).map(String::as_str),
            Some(kind)
        );
    }
    assert_eq!(
        codec::dumps(&parsed.value["values"], false),
        "[Infinity, -Infinity, NaN]"
    );
}

#[test]
fn untyped_toml_keeps_marker_like_strings_separate_from_wide_numbers() {
    let value = toml::parse("wide = 340282366920938463463374607431768211456\ntext = \"\\u0068angar_toml_integer_0_1\"\n").unwrap();
    assert_eq!(
        value["wide"].to_string(),
        "340282366920938463463374607431768211456"
    );
    assert_eq!(value["text"], "hangar_toml_integer_0_1");
    assert!(matches!(toml::parse("broken = ["), Err(Error::Invalid(_))));
}

#[test]
fn project_scopes_merge_config_and_records_without_crossing_git_roots() {
    let dir = tempfile::tempdir().unwrap();
    let codex = dir.path().join("codex");
    let repo = dir.path().join("repo");
    let nested = repo.join("nested");
    let old = repo.join("old");
    fs::create_dir_all(codex.join(".hangar-instrucoes")).unwrap();
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(&old).unwrap();
    fs::write(repo.join(".git"), "gitdir: elsewhere").unwrap();
    fs::write(
        codex.join("config.toml"),
        format!(
            "[projects.{}]\ntrust_level = \"trusted\"\n",
            serde_json::to_string(&nested).unwrap()
        ),
    )
    .unwrap();
    fs::write(codex.join(".hangar-instrucoes/old.json"), "{}").unwrap();
    let scopes = projects::scopes(&codex, None, |_| {
        Ok(json!({"alvo": old.join("AGENTS.override.md")}))
    })
    .unwrap();
    let expected = [repo, nested, old]
        .into_iter()
        .map(|path| fs::canonicalize(path).unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(scopes, expected);
}

#[test]
fn explicit_project_does_not_read_the_account_config_or_records() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".git"), "gitdir: elsewhere").unwrap();
    fs::write(dir.path().join("config.toml"), "invalid = [").unwrap();
    let scopes = projects::scopes(dir.path(), Some(dir.path()), |_| {
        panic!("Leitura inesperada do registro")
    })
    .unwrap();
    assert_eq!(
        scopes,
        BTreeSet::from([fs::canonicalize(dir.path()).unwrap()])
    );
}

#[test]
fn record_discovery_and_errors_preserve_the_existing_contract() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        projects::records(&dir.path().join("absent"))
            .unwrap()
            .is_empty()
    );
    assert!(projects::matches_json_record(
        Path::new("record.JSON"),
        true
    ));
    assert!(!projects::matches_json_record(
        Path::new("record.JSON"),
        false
    ));
    assert!(!projects::matches_json_record(
        Path::new("record.json.bak"),
        true
    ));
    fs::create_dir(dir.path().join(".hangar-instrucoes")).unwrap();
    fs::write(dir.path().join(".hangar-instrucoes/record.json"), "{}").unwrap();
    assert!(
        matches!(projects::scopes(dir.path(), None, |_| Err(Error::Invalid("registro".into()))), Err(Error::Invalid(message)) if message == "registro")
    );
    assert!(matches!(
        projects::scopes(dir.path(), None, |_| Ok(json!({"alvo": 1}))),
        Err(Error::Invalid(_))
    ));
    // O Codex só aceita tabela em `projects`.
    for config in ["projects = 1", "projects = \"/x\"", "projects = [\"/x\"]"] {
        fs::write(dir.path().join("config.toml"), config).unwrap();
        assert!(
            matches!(
                projects::scopes(dir.path(), None, |_| unreachable!()),
                Err(Error::Invalid(_))
            ),
            "{config}"
        );
    }
}

#[test]
fn composition_expands_repeated_imports_and_keeps_cycles_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("CLAUDE.md");
    fs::write(&main, "Início\r\n@child.md\r\n@child.md\rFim\r").unwrap();
    fs::write(dir.path().join("child.md"), "Regra\u{2028}@CLAUDE.md").unwrap();
    let rendered = render(
        &main,
        |line, base| line.trim().strip_prefix('@').map(|path| base.join(path)),
        |path| Ok(fs::canonicalize(path)?),
    )
    .unwrap();
    assert_eq!(
        rendered,
        "Início\nRegra\u{2028}@CLAUDE.md\nRegra\u{2028}@CLAUDE.md\nFim\n".as_bytes()
    );
}

#[test]
fn composition_propagates_the_host_resolution_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("CLAUDE.md");
    fs::write(&path, "Regras").unwrap();
    assert!(
        matches!(render(&path, |_, _| None, |_| Err(Error::Invalid("caminho".into()))), Err(Error::Invalid(message)) if message == "caminho")
    );
}

#[cfg(unix)]
#[test]
fn typed_toml_reports_a_broken_symlink_as_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("config.toml");
    std::os::unix::fs::symlink("absent", &link).unwrap();
    assert!(matches!(toml::read_typed(&link), Err(Error::Invalid(_))));
}
