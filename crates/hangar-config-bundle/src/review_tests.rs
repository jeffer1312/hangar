use crate::{
    ErasedFromAccounts, Services, TakenFromAccount,
    apply::{placement_hash, worktrees_hash},
    bundle::{Blob, Bundle, Error, Fingerprint, Outcome},
    files,
    paths::{self, Roots},
    source::{Context, Edit},
};
use serde_json::{Map, Value, json};
use std::{cell::Cell, collections::BTreeSet, path::Path, rc::Rc};

type Apply = crate::apply::Apply<UnusedServices>;
struct UnusedServices;
impl Services for UnusedServices {
    fn new(_: &Context) -> Self {
        Self
    }
    fn valid_account_name(_: &str) -> bool {
        panic!("serviço de conta inesperado")
    }
    fn is_own_hook(_: &str, _: &BTreeSet<String>) -> bool {
        panic!("serviço de hook inesperado")
    }
    fn apply_account(_: &mut Apply, _: &str, _: &Value) -> Result<(), Error> {
        panic!("serviço de conta inesperado")
    }
    fn apply_preferences(apply: &mut Apply) -> Result<(), Error> {
        assert!(apply.bundle.items["hangar_prefs"].get("prefs").is_none(), "serviço de preferências inesperado");
        Ok(())
    }
    fn status_line_command(&self) -> Option<String> {
        None
    }
    fn edit_values(&self, _: &Context, _: &Bundle, _: &str, _: Edit) -> Result<(), Error> {
        panic!("serviço de valores inesperado")
    }
    fn accept_value(
        &self,
        _: &Context,
        _: &str,
        _: &str,
        _: Value,
        _: &Map<String, Value>,
        _: bool,
    ) -> Result<Value, &'static str> {
        panic!("serviço de valores inesperado")
    }
    fn fingerprint(_: &Context, _: &str, _: &str) -> Result<Option<Fingerprint>, Error> {
        panic!("impresso inesperado")
    }
    fn erase_from_accounts(&self, _: &Context, _: &str, _: &[(Vec<String>, Value)], _: &BTreeSet<String>) -> ErasedFromAccounts {
        panic!("serviço de contas inesperado")
    }
    fn give_back_to_accounts(&self, _: &Context, _: &str, _: &[TakenFromAccount]) {
        panic!("serviço de contas inesperado")
    }
    async fn edit_codex(&self, _: &Context, _: &Path, _: &Value, _: bool) -> Result<Vec<String>, Error> {
        panic!("serviço Codex inesperado")
    }
}

fn roots(home: &std::path::Path) -> Roots {
    Roots {
        home: home.display().to_string(),
        claude: home.join(".claude").display().to_string(),
        codex: home.join(".codex").display().to_string(),
        hangar: home.join("checkout").display().to_string(),
    }
}

#[test]
fn malformed_warnings_are_discarded_before_application() {
    let mut source = Bundle::default();
    source.warnings.insert("engines".into(), json!("invalid"));
    source
        .warnings
        .insert("codex".into(), json!([{"code":"kept"}]));
    let mut decoded = Bundle::unpack(&source.pack().unwrap()).unwrap();
    assert!(!decoded.warnings.contains_key("engines"));
    decoded.warn("engines", "added", json!({}));
    assert_eq!(decoded.warnings["codex"], source.warnings["codex"]);
    assert_eq!(decoded.warnings["engines"][0]["code"], "added");
}

#[test]
fn what_to_erase_travels_only_when_asked() {
    let mut bundle = Bundle::default();
    bundle.items.insert("engines".into(), json!({"engines":{}}));
    let manual = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    assert!(manual.removed.is_empty());
    bundle.remove("api_keys/ak_1");
    let decoded = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    assert_eq!(decoded.removed, [("api_keys".to_owned(), ["ak_1".to_owned()].into())].into());
    assert!(decoded.items.contains_key("api_keys"), "o item só com o que apagar também é aplicado");
}

#[test]
fn a_preference_file_is_checked_and_replaced_under_the_lock_of_its_routes() {
    use hangar_placement::{PlacementConfig, UiMode, store};
    use hangar_workspace::worktree_settings::WorktreeSettings;
    for (key, erase) in [("placement", false), ("placement", true), ("worktrees", true)] {
        let home = tempfile::tempdir().unwrap();
        let context = Context::new(roots(home.path()));
        let worktrees = home.path().join(".hangar/worktree-settings.json");
        store::save(home.path(), &PlacementConfig::default()).unwrap();
        WorktreeSettings::default().save_at(&worktrees, home.path()).unwrap();
        let (file, hash) = if key == "placement" {
            (store::path(home.path()), placement_hash(&context).unwrap())
        } else {
            (worktrees, worktrees_hash(&context).unwrap())
        };
        let entry = format!("hangar_prefs/{key}");
        let mut bundle = Bundle::default();
        if erase {
            bundle.remove(&entry);
        } else {
            let config = PlacementConfig { ui_mode: UiMode::Ask, ..Default::default() };
            bundle.items.insert("hangar_prefs".into(), json!({"placement": config}));
        }
        let mut apply = Apply::new(context, bundle, "trava", Default::default());
        apply.expected = Some([(entry.clone(), hash)].into());
        let lock = file.with_extension("lock");
        let checked = Rc::new(Cell::new(false));
        let seen = checked.clone();
        let held = move || {
            let lock = std::fs::OpenOptions::new().read(true).write(true).open(lock).unwrap();
            assert!(matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)), "a rota gravaria no meio");
            seen.set(true);
        };
        files::with_publication_race(&file, held, || apply.apply_item("hangar_prefs")).unwrap();
        assert!(checked.get(), "{entry}");
        assert!(matches!(apply.outcomes[&entry], Outcome::Applied { replaced: true, .. }), "{entry}");
    }
}

#[test]
fn a_status_bar_without_the_command_of_this_machine_is_refused_and_the_local_one_stays() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    let settings = home.path().join(".claude/settings.json");
    let own = json!({"statusLine": {"type": "command", "command": "bash ~/minha.sh"}});
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, own.to_string()).unwrap();
    let mut bundle = Bundle::default();
    let bar = json!({"type": "command", "command": hangar_harness_hooks::status_line::PORTABLE});
    bundle.items.insert("claude_hooks".into(), json!({"statusLine": bar}));
    let mut apply = Apply::new(context, bundle, "barra", Default::default());
    let entry = "claude_hooks/statusLine";
    apply.expected = Some([(entry.to_owned(), Some("antes".to_owned()))].into());
    apply.apply_item("claude_hooks").unwrap();
    assert!(matches!(apply.outcomes[entry], Outcome::Refused { .. }));
    let warnings = apply.result("claude_hooks")["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|warning| warning["code"] == "config_sync_item_failed"));
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&settings).unwrap()).unwrap(), own);
}

#[test]
fn the_plain_print_ignores_only_the_execution_permission() {
    let files = |mode: u32, data: &[u8]| [("run.sh".to_owned(), Blob { data: data.to_vec(), mode })].into();
    let (exec, plain) = (Fingerprint::of(&files(0o755, b"x")), Fingerprint::of(&files(0o644, b"x")));
    assert_ne!(exec.full, plain.full);
    assert_eq!(exec.plain, plain.plain);
    assert_eq!(plain.plain, plain.full);
    assert_ne!(plain.plain, Fingerprint::of(&files(0o644, b"y")).plain);
}

#[test]
fn declared_background_without_blob_fails_without_writing() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    let native = context.native.clone();
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "hangar_appearance".into(),
        json!({"background":{"name":"image.png"},"native":{"theme":"dark"}}),
    );
    let mut apply = Apply::new(context, bundle, "review", Default::default());
    let error = apply.apply_item("hangar_appearance").unwrap_err();
    assert_eq!(error.code, "config_sync_invalid_bundle");
    assert!(!native.exists());
}

#[test]
fn canonical_paths_require_both_boundaries() {
    let roots = roots(std::path::Path::new("/users/example"));
    for tail in ["/notes", "/.hangar/versions/v1/scripts/tool"] {
        let path = format!("{}{tail}", roots.home);
        assert_eq!(
            paths::canonicalize(&format!("prefix{path}"), &roots),
            format!("prefix{path}")
        );
        for prefix in ["", "--file=", "\"", "file://"] {
            let value = paths::canonicalize(&format!("{prefix}{path}"), &roots);
            assert!(value.starts_with(&format!("{prefix}⟦")), "{value}");
        }
    }
}

#[cfg(unix)]
#[test]
fn unchanged_bytes_still_tighten_private_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("private.json");
    std::fs::write(&path, b"secret").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let incoming = [(
        String::new(),
        Blob {
            data: b"secret".to_vec(),
            mode: 0o600,
        },
    )]
    .into();
    let (changed, _) = files::write_entry(
        &path,
        "file",
        &incoming,
        false,
        &roots(home.path()),
        &home.path().join("backups"),
    )
    .unwrap();
    assert!(changed);
    assert_eq!(files::mode(&path).unwrap(), 0o600);
    assert_eq!(std::fs::read(&path).unwrap(), b"secret");
}

#[test]
fn a_folder_that_cannot_be_given_back_stays_whole_on_both_sides() {
    let home = tempfile::tempdir().unwrap();
    let (at, from) = (home.path().join("skill"), home.path().join("antes"));
    let backups = home.path().join("backups");
    for (path, text) in [(at.join("SKILL.md"), "do lote"), (at.join(".git/HEAD"), "ref: main"), (from.join("SKILL.md"), "de antes")] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    // O lugar no backup já está ocupado: o segundo movimento falha, com o repositório já fora da pasta.
    let taken = files::backup_path(&at, &roots(home.path()), &backups).unwrap();
    std::fs::create_dir_all(taken.join("ocupado")).unwrap();
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
    assert!(files::put_back(&at, &from, &roots(home.path()), &backups).is_err());
    assert_eq!((read(at.join("SKILL.md")), read(at.join(".git/HEAD"))), ("do lote".to_owned(), "ref: main".to_owned()));
    assert_eq!((read(from.join("SKILL.md")), from.join(".git").exists()), ("de antes".to_owned(), false));
    std::fs::remove_dir_all(&taken).unwrap();
    // O que ia voltar some depois de o do lote sair: o do lote volta para o lugar.
    let gone = from.clone();
    let vanish = move || std::fs::remove_file(gone.join("SKILL.md")).and_then(|()| std::fs::remove_dir(gone)).unwrap();
    std::fs::remove_dir_all(at.join(".git")).unwrap();
    assert!(files::with_publication_race(&at, vanish, || files::put_back(&at, &from, &roots(home.path()), &backups)).is_err());
    assert_eq!(read(at.join("SKILL.md")), "do lote");
}

#[cfg(unix)]
#[test]
fn what_returns_from_another_disk_is_copied_whole_before_the_current_one_leaves() {
    let home = tempfile::tempdir().unwrap();
    let disk = home.path().join("disco");
    let (at, from, backups) = (home.path().join("skills/x"), disk.join("x"), home.path().join("backups"));
    for (path, text) in [(at.join("SKILL.md"), "do lote"), (at.join(".git/HEAD"), "ref: main"), (from.join("SKILL.md"), "de antes")] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
    let back = || files::with_other_disk(&disk, || files::put_back(&at, &from, &roots(home.path()), &backups));
    // Um soquete não se copia: a cópia para no meio.
    let stuck = from.join("z");
    drop(std::os::unix::net::UnixListener::bind(&stuck).unwrap());
    assert!(back().is_err());
    assert_eq!((read(at.join("SKILL.md")), read(at.join(".git/HEAD"))), ("do lote".to_owned(), "ref: main".to_owned()));
    assert!(!backups.exists(), "o que está no lugar nem saiu");
    std::fs::remove_file(&stuck).unwrap();
    back().unwrap();
    assert_eq!((read(at.join("SKILL.md")), read(at.join(".git/HEAD"))), ("de antes".to_owned(), "ref: main".to_owned()));
    assert_eq!(read(from.join(".git/HEAD")), "ref: main", "o repositório passa pelo backup, onde a retomada o acha");
    let left: Vec<_> = std::fs::read_dir(at.parent().unwrap()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["x"], "nada sobra ao lado");
}

#[test]
fn json_application_reports_and_retains_the_external_last_window_write() {
    let home = tempfile::tempdir().unwrap();
    let target = home.path().join("settings.json");
    std::fs::write(&target, br#"{"original":true}"#).unwrap();
    let outside = target.clone();
    let error = files::with_publication_race(
        &target,
        move || {
            std::fs::write(&outside, br#"{"external":true}"#).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o640)).unwrap();
            }
        },
        || {
            files::edit_json(&target, &home.path().join("backups"), |value| {
                value["generated"] = json!(true);
                Ok(())
            })
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "config_sync_changed");
    let saved = retained_version(home.path(), &error.message, br#"{"external":true}"#);
    #[cfg(unix)]
    assert_eq!(files::mode(&saved).unwrap(), 0o640);
    std::fs::write(&target, b"third writer").unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"third writer");
    assert_eq!(std::fs::read(saved).unwrap(), br#"{"external":true}"#);
}

#[test]
fn json_application_does_not_replace_a_concurrently_created_file() {
    let home = tempfile::tempdir().unwrap();
    let target = home.path().join("settings.json");
    let outside = target.clone();
    let error = files::with_publication_race(
        &target,
        move || std::fs::write(outside, b"external creation").unwrap(),
        || {
            files::edit_json(&target, &home.path().join("backups"), |value| {
                value["generated"] = json!(true);
                Ok(())
            })
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "config_sync_changed");
    assert_eq!(std::fs::read(target).unwrap(), b"external creation");
}

fn retained_version(folder: &std::path::Path, error: &str, expected: &[u8]) -> std::path::PathBuf {
    let saved = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".hangar-recovery-")
        })
        .expect("versão deslocada retida");
    assert!(error.contains(saved.to_str().unwrap()), "{error}");
    assert_eq!(std::fs::read(&saved).unwrap(), expected);
    saved
}

#[test]
fn package_application_resolves_destination_paths_and_preserves_local_settings() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    let settings = Path::new(&context.roots.claude).join("settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let original = br#"{"model":"local","hooks":{"Stop":[]},"env":{"LOCAL":"kept"}}"#;
    std::fs::write(&settings, original).unwrap();
    let mut bundle = Bundle::default();
    bundle.items.insert("claude_settings".into(), json!({"settings":{
        "model":"incoming","hooks":{"Stop":[{"hooks":[{"command":"unexpected"}]}]},"env":{"REMOTE":"ignored"}
    }}));
    bundle.items.insert(
        "claude_skills".into(),
        json!({"entries":{
            "skills/custom":{"kind":"dir","files":["SKILL.md","asset.bin"],"text":["SKILL.md"]}
        }}),
    );
    for (name, data) in [
        (
            "SKILL.md",
            b"Use \xe2\x9f\xa6HOME\xe2\x9f\xa7/data".to_vec(),
        ),
        (
            "asset.bin",
            b"\xff\x00\xe2\x9f\xa6HOME\xe2\x9f\xa7".to_vec(),
        ),
    ] {
        bundle.files.insert(
            format!("files/claude_skills/skills/custom/{name}"),
            Blob { data, mode: 0o600 },
        );
    }
    let decoded = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    let mut apply = Apply::new(context.clone(), decoded, "application", Default::default());
    for item in ["claude_settings", "claude_skills"] {
        let result = apply.apply_item(item);
        apply.finish_item(item, result);
        assert_eq!(apply.report()["items"][item]["status"], "applied");
    }
    let actual = crate::source::read_json(&settings).unwrap();
    assert_eq!(actual["model"], "incoming");
    assert_eq!(actual["env"]["LOCAL"], "kept");
    assert!(actual["env"].get("REMOTE").is_none());
    assert!(actual["hooks"]["Stop"].as_array().unwrap().is_empty());
    let skill = Path::new(&context.roots.claude).join("skills/custom");
    assert_eq!(
        std::fs::read_to_string(skill.join("SKILL.md")).unwrap(),
        format!("Use {}/data", context.roots.home.replace('\\', "/"))
    );
    assert_eq!(
        std::fs::read(skill.join("asset.bin")).unwrap(),
        b"\xff\x00\xe2\x9f\xa6HOME\xe2\x9f\xa7"
    );
    let backup = std::fs::read_dir(apply.backups.join("json"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let saved = crate::source::read_json(&backup).unwrap();
    assert_eq!(
        saved["conteudo_hex"],
        original
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let mut again = Apply::new(context, apply.bundle, "same", Default::default());
    for item in ["claude_settings", "claude_skills"] {
        let result = again.apply_item(item);
        again.finish_item(item, result);
        assert_eq!(again.report()["items"][item]["status"], "same");
    }
}

#[test]
fn invalid_skill_entry_is_reported_without_writing_outside_the_destination() {
    let home = tempfile::tempdir().unwrap();
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "claude_skills".into(),
        json!({"entries":{
            "skills/custom":{"kind":"dir","files":["../../outside"],"text":[]}
        }}),
    );
    let mut apply = Apply::new(
        Context::new(roots(home.path())),
        bundle,
        "invalid",
        Default::default(),
    );
    apply.apply_item("claude_skills").unwrap();
    assert_eq!(
        apply.report["claude_skills"]["warnings"][0]["code"],
        "config_sync_invalid_entry"
    );
    assert!(!home.path().join("outside").exists());
    assert!(
        !Path::new(&apply.context.roots.claude)
            .join("skills/custom")
            .exists()
    );
}

#[test]
fn malformed_input_preserves_skills_with_an_invalid_file_list() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    let skill = Path::new(&context.roots.claude).join("skills");
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "claude_skills".into(),
        json!({"entries":{
            "skills/missing":{"kind":"dir"},
            "skills/not-array":{"kind":"dir","files":"SKILL.md"},
            "skills/mixed":{"kind":"dir","files":["README.md",false]},
            "skills/empty":{"kind":"dir","files":[]}
        }}),
    );
    bundle.files.insert(
        "files/claude_skills/skills/mixed/README.md".into(),
        Blob {
            data: b"incoming".to_vec(),
            mode: 0o644,
        },
    );
    for name in ["missing", "not-array", "mixed", "empty"] {
        std::fs::create_dir_all(skill.join(name)).unwrap();
        std::fs::write(skill.join(name).join("SKILL.md"), b"local").unwrap();
    }
    let decoded = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    let mut apply = Apply::new(context, decoded, "invalid-files", Default::default());
    apply.apply_item("claude_skills").unwrap();
    let warnings = apply.report["claude_skills"]["warnings"]
        .as_array()
        .unwrap();
    for name in ["missing", "not-array", "mixed"] {
        assert!(
            warnings
                .iter()
                .any(|warning| warning["code"] == "config_sync_invalid_entry"
                    && warning["params"]["entry"] == format!("skills/{name}")),
            "{name}"
        );
        assert_eq!(
            std::fs::read(skill.join(name).join("SKILL.md")).unwrap(),
            b"local"
        );
    }
    assert!(skill.join("empty").is_dir());
    assert!(!skill.join("empty/SKILL.md").exists());
}

#[test]
fn malformed_input_refuses_hook_groups_before_writing_files() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    let script = Path::new(&context.roots.claude).join("hooks/script.sh");
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "claude_hooks".into(),
        json!({
            "entries":{"hooks/script.sh":{"kind":"file","files":[""],"text":[]}},
            "hooks":{"Stop":[17]}
        }),
    );
    bundle.files.insert(
        "files/claude_hooks/hooks/script.sh".into(),
        Blob {
            data: b"incoming".to_vec(),
            mode: 0o644,
        },
    );
    let decoded = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    let mut apply = Apply::new(context, decoded, "invalid-hooks", Default::default());
    let error = apply.apply_item("claude_hooks").unwrap_err();
    assert_eq!(error.code, "config_sync_invalid_bundle");
    assert!(!script.exists());
}

#[test]
fn malformed_input_does_not_ignore_a_broken_local_skill_catalog() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    std::fs::create_dir_all(&context.roots.hangar).unwrap();
    std::fs::write(
        Path::new(&context.roots.hangar).join("skills"),
        b"not a directory",
    )
    .unwrap();
    let skill = Path::new(&context.roots.claude).join("skills/custom/SKILL.md");
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "claude_skills".into(),
        json!({"entries":{
            "skills/custom":{"kind":"dir","files":["SKILL.md"],"text":[]}
        }}),
    );
    bundle.files.insert(
        "files/claude_skills/skills/custom/SKILL.md".into(),
        Blob {
            data: b"incoming".to_vec(),
            mode: 0o644,
        },
    );
    let decoded = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    let mut apply = Apply::new(context, decoded, "broken-catalog", Default::default());
    let error = apply.apply_item("claude_skills").unwrap_err();
    assert_eq!(error.code, "config_sync_io");
    assert!(!skill.exists());
}
