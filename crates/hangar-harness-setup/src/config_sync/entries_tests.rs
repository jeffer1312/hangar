//! Duas pastas pessoais de verdade, do retrato ao resultado por entrada. O cadastro de chaves e os ajustes de sessão têm
//! dono no servidor, e as provas deles ficam lá.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use hangar_main_machine::{MainView, ReleaseAction, Side, State, plan};
use serde_json::{Value, json};

use super::{
    apply::Apply,
    apply_run::run_entries,
    bundle::{Bundle, Outcome},
    entries::{Snapshot, can_delete, compare, hide_carried, note_resets, pack, snapshot},
    export::{Context, OWN_HOOKS, read_json},
    files,
    paths::Roots,
    portable::reset_hash,
    rules,
};

const ITEMS: [&str; 3] = ["hangar_prefs", "engines", "claude_instructions"];
const RULE: &str = "claude_instructions/rules/a.md";

struct Machine {
    home: tempfile::TempDir,
    ctx: Context,
}

impl Machine {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let at = |path: &str| home.path().join(path).display().to_string();
        let ctx = Context::new(Roots { home: home.path().display().to_string(), claude: at(".claude"), codex: at(".codex"), hangar: at("checkout") });
        let machine = Self { home, ctx: Context { exec_unknown: false, ..ctx } };
        std::fs::create_dir_all(machine.path(".claude/rules")).unwrap();
        machine
    }
    fn path(&self, path: &str) -> PathBuf {
        self.home.path().join(path)
    }
    fn write(&self, path: &str, content: impl ToString) {
        std::fs::write(self.path(path), content.to_string()).unwrap();
        // O modo entra na comparação, e o de criação depende da máquina que roda a prova.
        files::chmod(&self.path(path), 0o644).unwrap();
    }
    fn text(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap()
    }
    /// Uma conta do Hangar com este `settings.json`.
    fn account(&self, name: &str, settings: &Value) {
        std::fs::create_dir_all(self.path(&format!(".claude-{name}"))).unwrap();
        self.write(&format!(".claude-{name}/.hangar-conta"), "");
        self.write(&format!(".claude-{name}/settings.json"), settings);
    }
    fn note(&self, changes: Value, remove: &[&str]) {
        let remove = remove.iter().map(|key| (*key).to_owned()).collect();
        note_resets(self.home.path(), &self.ctx.preferences, changes.as_object().unwrap(), &remove).unwrap();
    }
    fn prefs(&self) -> Value {
        read_json(&self.ctx.preferences).unwrap()
    }
    fn snapshot(&self) -> Snapshot {
        snapshot(&self.ctx, &ITEMS)
    }
    async fn receive(&self, bundle: &Bundle, expected: BTreeMap<String, Option<String>>) -> Apply {
        let bundle = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
        run_entries(Apply::new(self.ctx.clone(), bundle, "prova", Default::default()), expected).await.unwrap()
    }
    /// Traz as entradas de `main` como o ciclo faz: com o hash que esta máquina tinha na comparação.
    async fn take(&self, main: &Machine, entries: &[&str]) -> BTreeMap<String, Outcome> {
        let sides = compare(&self.snapshot(), &main.snapshot(), &BTreeMap::new()).here;
        let hash = |entry: &str| match sides.get(entry) {
            Some(Side::Present(hash)) => Some(hash.clone()),
            _ => None,
        };
        let expected = entries.iter().map(|entry| ((*entry).to_owned(), hash(entry))).collect();
        let entries = entries.iter().map(|entry| (*entry).to_owned()).collect();
        self.receive(&pack(&main.ctx, &entries).unwrap(), expected).await.outcomes
    }
}

fn applied(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Applied { stored, received, .. } if stored == received)
}

fn row(id: &str) -> Value {
    json!({"id": id, "kind": "openai", "name": "", "base_url": "https://api.groq.com/openai/v1", "api_key": id, "model": ""})
}

#[tokio::test]
async fn a_corrupted_file_moves_nothing_and_an_empty_home_takes_everything() {
    let (main, here) = (Machine::new(), Machine::new());
    main.write(".claude/runtime-config.json", json!({"notify_finished": false, "llm_model": "a", "editor": "code", "sync": true}));
    main.write(".claude/engines.json", json!({"x": {"base_url": "https://x.example", "api_key": "k", "model": "m"}}));
    main.write(".claude/rules/a.md", "regra");
    let decide = |here: &Machine| {
        let both = compare(&here.snapshot(), &main.snapshot(), &BTreeMap::new());
        plan(&both.here, &MainView { sides: &both.main, released: &both.released }, &State::default())
    };
    let all = [RULE, "engines/x", "hangar_prefs/notify_finished", "hangar_prefs/service:organization"];
    let found = decide(&here);
    assert_eq!(found.take, all, "o que é da máquina e o arquivo que não existe ficam fora");
    let outcomes = here.take(&main, &all).await;
    assert!(outcomes.len() == all.len() && outcomes.values().all(applied), "{outcomes:?}");
    assert_eq!(here.snapshot().sides, main.snapshot().sides);
    for file in [".claude/runtime-config.json", ".claude/engines.json"] {
        here.write(file, "{quebrado");
    }
    let broken = decide(&here);
    assert!(broken.take.is_empty() && broken.send.is_empty() && broken.conflicts.is_empty(), "{broken:?}");
    assert_eq!(here.snapshot().unread.keys().collect::<Vec<_>>(), ["engines", "hangar_prefs"]);
}

#[tokio::test]
async fn each_entry_says_what_happened_to_it() {
    let (main, here) = (Machine::new(), Machine::new());
    main.write(".claude/runtime-config.json", json!({"notify_finished": false, "dictation_max_minutes": 31, "tts_speed": 2}));
    here.write(".claude/runtime-config.json", json!({"notify_finished": true, "tts_speed": 1}));
    let entries = ["hangar_prefs/dictation_max_minutes", "hangar_prefs/notify_finished", "hangar_prefs/jev_padrao"];
    let outcomes = here.take(&main, &entries).await;
    assert_eq!(outcomes[entries[0]], Outcome::refused("config_sync_pref_rejected"));
    assert!(matches!(outcomes[entries[1]], Outcome::Applied { replaced: true, .. }));
    assert_eq!(outcomes[entries[2]], Outcome::refused("config_sync_entry_missing"));
    // Mudou aqui depois da decisão, e uma entrada que ninguém pediu veio junto.
    let bundle = pack(&main.ctx, &["hangar_prefs/tts_speed", "hangar_prefs/dictation_max_minutes"].map(str::to_owned).into()).unwrap();
    let apply = here.receive(&bundle, [("hangar_prefs/tts_speed".to_owned(), Some("outro".to_owned()))].into()).await;
    assert_eq!(apply.outcomes["hangar_prefs/tts_speed"], Outcome::Stale);
    assert_eq!(here.prefs(), json!({"notify_finished": false, "tts_speed": 1}));
}

#[tokio::test]
async fn a_service_travels_whole_and_the_local_transcriber_keeps_its_place() {
    let (main, here) = (Machine::new(), Machine::new());
    let (transcription, organization) = ("hangar_prefs/service:transcription", "hangar_prefs/service:organization");
    let whisper = json!({"id": "w", "kind": "whisper_cpp", "executable_path": "/w", "model_path": "/m"});
    let url = "https://api.example/v1";
    main.write(".claude/runtime-config.json", json!({"transcription_providers": [row("b")],
        "llm_base_url": url, "llm_api_key": "main", "llm_model": "um"}));
    here.write(".claude/runtime-config.json", json!({"transcription_providers": [whisper, row("a")],
        "llm_base_url": url, "llm_api_key": "here", "llm_model": "um", "llm_reasoning_effort": "high"}));
    let outcomes = here.take(&main, &[transcription, organization]).await;
    assert!(outcomes.values().all(applied), "{outcomes:?}");
    let prefs = here.prefs();
    let ids: Vec<_> = prefs["transcription_providers"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["w", "b"]);
    assert_eq!((&prefs["llm_api_key"], prefs.get("llm_reasoning_effort")), (&json!("main"), None), "um lado vence inteiro");
    assert_eq!(here.snapshot().sides, main.snapshot().sides);
    // Virou local na principal: as outras continuam como estão.
    main.write(".claude/runtime-config.json", json!({"transcription_providers": [whisper],
        "llm_base_url": "http://192.168.0.2:8080/v1", "llm_api_key": "main", "llm_model": "um"}));
    let sides = main.snapshot().sides;
    assert_eq!((&sides[transcription], &sides[organization]), (&Side::Retained, &Side::Retained));
    let outcomes = here.take(&main, &[organization]).await;
    assert_eq!(outcomes[organization], Outcome::refused("config_sync_entry_missing"));
    assert_eq!(here.prefs(), prefs);
}

#[test]
fn what_the_other_version_does_not_know_stays() {
    let (main, here) = (Machine::new(), Machine::new());
    main.write(".claude/runtime-config.json", json!({"llm_model": "a", "notify_dead": true}));
    let mut newer = main.snapshot();
    let service = "hangar_prefs/service:organization";
    newer.fields.get_mut(service).unwrap().insert("hangar_prefs/llm_region".into());
    newer.sides.insert("hangar_prefs/nova".into(), Side::Present("1".into()));
    let sides = compare(&here.snapshot(), &newer, &BTreeMap::new()).main;
    assert_eq!((&sides[service], &sides["hangar_prefs/nova"]), (&Side::Retained, &Side::Retained));
    assert!(matches!(sides["hangar_prefs/notify_dead"], Side::Present(_)));
}

#[tokio::test]
async fn back_to_the_default_is_a_value_that_travels() {
    let (main, here) = (Machine::new(), Machine::new());
    let entry = "hangar_prefs/notify_finished";
    here.write(".claude/runtime-config.json", json!({"notify_finished": false}));
    assert!(!main.snapshot().sides.contains_key(entry), "sumir não é voltar ao padrão");
    main.note(json!({}), &["notify_finished", "llm_api_key"]);
    let reset = Side::Present(reset_hash());
    let sides = main.snapshot().sides;
    assert_eq!((sides.get(entry), sides.len()), (Some(&reset), 1), "serviço com chave não entra");
    assert!(applied(&here.take(&main, &[entry]).await[entry]));
    assert_eq!(here.prefs(), json!({}));
    assert_eq!(here.snapshot().sides.get(entry), Some(&reset));
    main.write(".claude/runtime-config.json", json!({"notify_finished": true}));
    main.note(json!({"notify_finished": true}), &[]);
    std::fs::remove_file(&main.ctx.preferences).unwrap();
    assert!(main.snapshot().sides.is_empty(), "o registro velho não manda o padrão quando o arquivo some");
}

#[test]
fn a_value_written_outside_the_settings_route_clears_the_old_reset() {
    let entry = "hangar_prefs/notify_finished";
    let by_hand = Machine::new();
    by_hand.note(json!({}), &["notify_finished"]);
    by_hand.write(".claude/runtime-config.json", json!({"notify_finished": true}));
    assert!(matches!(&by_hand.snapshot().sides[entry], Side::Present(hash) if *hash != reset_hash()));
    let manual = Machine::new();
    manual.note(json!({}), &["notify_finished"]);
    let mut bundle = Bundle::default();
    bundle.items.insert("hangar_prefs".into(), json!({"prefs": {"notify_finished": true}}));
    Apply::new(manual.ctx.clone(), bundle, "manual", Default::default()).apply_item("hangar_prefs").unwrap();
    for machine in [by_hand, manual] {
        std::fs::remove_file(&machine.ctx.preferences).unwrap();
        assert!(machine.snapshot().sides.is_empty());
    }
}

#[tokio::test]
async fn a_service_from_before_the_queue_enters_the_queue_that_is_here() {
    let (main, here) = (Machine::new(), Machine::new());
    let entry = "hangar_prefs/service:transcription";
    let whisper = json!({"id": "w", "kind": "whisper_cpp", "executable_path": "/w", "model_path": "/m"});
    here.write(".claude/runtime-config.json", json!({"transcription_providers": [whisper, row("a")]}));
    main.write(".claude/runtime-config.json", json!({"groq_api_key": "gsk_main", "transcription_model": "m"}));
    let outcomes = here.take(&main, &[entry]).await;
    let Outcome::Applied { stored: Some(stored), received: Some(_), replaced: true } = &outcomes[entry] else { panic!("{outcomes:?}") };
    let prefs = here.prefs();
    let rows = prefs["transcription_providers"].as_array().unwrap();
    assert_eq!((rows.len(), &rows[0]["id"]), (2, &json!("w")));
    assert_eq!((&rows[1]["api_key"], &rows[1]["model"]), (&json!("gsk_main"), &json!("m")));
    assert_eq!(here.snapshot().sides[entry], Side::Present(stored.clone()), "não fica retido");
    // Sem chave não há linha a montar: só com o transcritor daqui, nada é gravado.
    main.write(".claude/runtime-config.json", json!({"transcription_model": "outro"}));
    assert_eq!(here.take(&main, &[entry]).await[entry], Outcome::refused("config_sync_local_only"));
    assert_eq!(here.prefs(), prefs);
}

#[tokio::test]
async fn shortcuts_with_a_path_of_the_home_folder_arrive_whole() {
    let (main, here) = (Machine::new(), Machine::new());
    let entry = "hangar_prefs/shortcuts";
    let list = |machine: &Machine| {
        let home = machine.ctx.roots.home.replace('\\', "/");
        json!([
            {"id": "a", "type": "shell", "label": "A", "command": format!("cat \"{home}/x\"")},
            {"id": "b", "type": "send_text", "label": "B", "text": format!("leia {home}/x\nresuma")},
        ])
    };
    main.write(".claude/runtime-config.json", json!({"shortcuts": list(&main).to_string()}));
    let outcomes = here.take(&main, &[entry]).await;
    assert!(applied(&outcomes[entry]), "{outcomes:?}");
    let saved: Value = serde_json::from_str(here.prefs()["shortcuts"].as_str().unwrap()).unwrap();
    assert_eq!(saved, list(&here));
    assert_eq!(here.snapshot().sides, main.snapshot().sides);
}

#[tokio::test]
async fn a_file_gone_after_the_decision_does_not_travel_as_the_default() {
    use hangar_workspace::worktree_settings::WorktreeSettings;
    let (main, here) = (Machine::new(), Machine::new());
    let entries = ["hangar_prefs/placement", "hangar_prefs/worktrees"];
    let bundle = pack(&main.ctx, &entries.map(str::to_owned).into()).unwrap();
    let outcomes = here.receive(&bundle, entries.map(|entry| (entry.to_owned(), None)).into()).await.outcomes;
    for entry in entries {
        assert_eq!(outcomes[entry], Outcome::refused("config_sync_entry_missing"));
    }
    let file = here.path(".hangar/worktree-settings.json");
    assert!(!here.path(".hangar/placement.json").exists() && !file.exists());
    // Na cópia manual, o padrão da origem ainda troca o que está aqui.
    WorktreeSettings { inactive_days: Some(5), ..Default::default() }.save_at(&file, here.home.path()).unwrap();
    Apply::new(here.ctx.clone(), bundle, "manual", Default::default()).apply_item("hangar_prefs").unwrap();
    assert_eq!(WorktreeSettings::load_at(&file).unwrap(), WorktreeSettings::default());
}

#[test]
fn the_copy_in_place_of_a_link_follows_what_was_edited_by_hand() {
    let here = Machine::new();
    here.write(".claude/AGENTS.md", "regras");
    let (target, copy) = (here.path(".claude/AGENTS.md"), here.path(".claude/CLAUDE.md"));
    rules::copy_link(here.home.path(), "CLAUDE.md", &copy, "AGENTS.md", &target).unwrap();
    let link = here.snapshot().sides["claude_instructions/CLAUDE.md"].clone();
    here.write(".claude/AGENTS.md", "outras");
    assert_eq!(here.snapshot().sides["claude_instructions/CLAUDE.md"], link);
    assert_eq!(here.text(".claude/CLAUDE.md"), "outras");
}

#[tokio::test]
async fn only_what_was_released_to_delete_goes_and_its_copy_stays_in_the_backup() {
    let here = Machine::new();
    here.write(".claude/runtime-config.json", json!({"llm_model": "a", "llm_api_key": "k", "notify_dead": true}));
    here.write(".claude/engines.json", json!({"velho": {"model": "m"}, "fica": {"model": "m"}}));
    here.write(".claude/rules/a.md", "regra");
    let entries = [RULE, "engines/velho", "hangar_prefs/notify_dead", "hangar_prefs/service:organization"];
    let sides = here.snapshot().sides;
    let mut bundle = Bundle::default();
    let mut expected = BTreeMap::new();
    for entry in entries {
        bundle.remove(entry);
        let Side::Present(hash) = &sides[entry] else { panic!("{entry}") };
        expected.insert(entry.to_owned(), Some(hash.clone()));
    }
    let apply = here.receive(&bundle, expected).await;
    for entry in entries {
        assert_eq!(apply.outcomes[entry], Outcome::Applied { stored: None, received: None, replaced: true }, "{entry}");
    }
    assert_eq!(here.snapshot().sides.keys().collect::<Vec<_>>(), ["engines/fica"]);
    for file in ["runtime-config.json", "engines.json", "rules/a.md"] {
        assert!(apply.backups.join("files/.claude").join(file).exists(), "{file}");
    }
}

#[tokio::test]
async fn the_files_the_rules_send_the_agent_to_read_travel_with_them() {
    let (main, here) = (Machine::new(), Machine::new());
    std::fs::create_dir_all(main.path(".claude/docs/guias")).unwrap();
    main.write(".claude/docs/contas.md", "contas");
    main.write(".claude/docs/guias/a.md", "guia");
    main.write(".claude/docs/manual.pdf", "anexo");
    std::fs::create_dir_all(main.path(".claude/docs/pasta.md")).unwrap();
    main.write(".claude/docs/pasta.md/b.md", "guia");
    main.write(".claude/CLAUDE.local.md", "só desta máquina");
    let entries = ["claude_instructions/docs/contas.md"];
    assert_eq!(main.snapshot().sides.keys().collect::<Vec<_>>(), entries, "anexo e subpasta ficam");
    let outcomes = here.take(&main, &entries).await;
    assert!(outcomes.len() == entries.len() && outcomes.values().all(applied), "{outcomes:?}");
    assert_eq!(here.text(".claude/docs/contas.md"), "contas");
    assert_eq!(here.snapshot().sides, main.snapshot().sides);
}

#[tokio::test]
async fn an_engine_on_this_network_stays() {
    let (main, here) = (Machine::new(), Machine::new());
    main.write(".claude/engines.json", json!({"perto": {"base_url": "http://10.0.0.5:4000", "api_key": "k", "model": "m"}}));
    assert_eq!(main.snapshot().sides["engines/perto"], Side::Retained);
    let entries = ["engines/perto".to_owned()].into();
    let outcomes = here.receive(&pack(&main.ctx, &entries).unwrap(), [("engines/perto".to_owned(), None)].into()).await.outcomes;
    assert_eq!(outcomes["engines/perto"], Outcome::refused("config_sync_local_address"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_rule_that_is_a_link_stays_a_link_and_the_hangar_block_never_travels() {
    use hangar_registration::claude_md_block::{END, START};
    let (main, here) = (Machine::new(), Machine::new());
    let block = |version: &str| format!("{START}\n{version}\n{END}\n");
    main.write(".claude/AGENTS.md", format!("regras\n\n{}", block("novo")));
    std::os::unix::fs::symlink("AGENTS.md", main.path(".claude/CLAUDE.md")).unwrap();
    here.write(".claude/CLAUDE.md", format!("antigas\n\n{}", block("velho")));
    let entries = ["claude_instructions/AGENTS.md", "claude_instructions/CLAUDE.md"];
    let outcomes = here.take(&main, &entries).await;
    assert!(outcomes.values().all(applied), "{outcomes:?}");
    assert_eq!(std::fs::read_link(here.path(".claude/CLAUDE.md")).unwrap(), PathBuf::from("AGENTS.md"));
    let text = here.text(".claude/AGENTS.md");
    assert!(text.starts_with("regras") && text.contains("velho") && !text.contains("novo"), "{text}");
    assert_eq!(here.snapshot().sides, main.snapshot().sides, "versões diferentes do bloco não são mudança");
    let blank = Machine::new();
    blank.write(".claude/CLAUDE.md", block("novo"));
    assert!(blank.snapshot().sides.is_empty(), "o arquivo que o instalador cria não é regra de ninguém");
    std::os::unix::fs::symlink("sumiu.md", blank.path(".claude/rules/b.md")).unwrap();
    assert_eq!(blank.snapshot().sides["claude_instructions/rules/b.md"], Side::Unread);
}

#[cfg(unix)]
#[tokio::test]
async fn links_in_opposite_directions_never_leave_the_rules_without_a_file() {
    use std::os::unix::fs::symlink;
    let (agents, claude) = ("claude_instructions/AGENTS.md", "claude_instructions/CLAUDE.md");
    let main = Machine::new();
    main.write(".claude/CLAUDE.md", "regras");
    symlink("CLAUDE.md", main.path(".claude/AGENTS.md")).unwrap();
    let reversed = || {
        let here = Machine::new();
        here.write(".claude/AGENTS.md", "regras");
        symlink("AGENTS.md", here.path(".claude/CLAUDE.md")).unwrap();
        here
    };
    let settled = |here: &Machine| {
        assert_eq!(std::fs::read_link(here.path(".claude/AGENTS.md")).unwrap(), PathBuf::from("CLAUDE.md"));
        assert!(!here.path(".claude/CLAUDE.md").is_symlink());
        assert_eq!(here.text(".claude/AGENTS.md"), "regras");
        assert_eq!(here.snapshot().sides, main.snapshot().sides);
    };
    let here = reversed();
    let outcomes = here.take(&main, &[agents, claude]).await;
    assert!(outcomes.values().all(applied), "{outcomes:?}");
    settled(&here);
    // Só o link: o alvo ainda leva a ele.
    let here = reversed();
    assert_eq!(here.take(&main, &[agents]).await[agents], Outcome::refused("config_sync_link_cycle"));
    assert_eq!(here.text(".claude/CLAUDE.md"), "regras");
    let here = reversed();
    let bundle = pack(&main.ctx, &[agents, claude].map(str::to_owned).into()).unwrap();
    Apply::new(here.ctx.clone(), bundle, "manual", Default::default()).apply_item("claude_instructions").unwrap();
    settled(&here);
    // Aqui a outra regra é um link para fora: só o link de uma para a outra sai, e o arquivo de fora fica como está.
    let here = Machine::new();
    here.write("fora.md", "regras");
    symlink("../fora.md", here.path(".claude/AGENTS.md")).unwrap();
    symlink("AGENTS.md", here.path(".claude/CLAUDE.md")).unwrap();
    let outcomes = here.take(&main, &[agents, claude]).await;
    assert!(outcomes.values().all(applied), "{outcomes:?}");
    settled(&here);
    assert_eq!(here.text("fora.md"), "regras");
}

#[cfg(unix)]
#[tokio::test]
async fn two_equal_rules_stay_two_files_and_an_older_hangar_does_not_undo_a_link() {
    let (entry, main, equal) = ("claude_instructions/CLAUDE.md", Machine::new(), Machine::new());
    for path in [".claude/AGENTS.md", ".claude/CLAUDE.md"] {
        main.write(path, "regras");
    }
    let linked = |here: &Machine| {
        here.write(".claude/AGENTS.md", "regras");
        std::os::unix::fs::symlink("AGENTS.md", here.path(".claude/CLAUDE.md")).unwrap();
    };
    linked(&equal);
    assert!(applied(&equal.take(&main, &[entry]).await[entry]));
    assert!(!equal.path(".claude/CLAUDE.md").is_symlink());
    // O pacote de um Hangar anterior não diz o que é link: o daqui fica.
    let older = Machine::new();
    linked(&older);
    let mut bundle = pack(&main.ctx, &[entry.to_owned()].into()).unwrap();
    bundle.items["claude_instructions"]["entries"]["CLAUDE.md"].as_object_mut().unwrap().shift_remove("plain");
    Apply::new(older.ctx.clone(), bundle, "manual", Default::default()).apply_item("claude_instructions").unwrap();
    assert!(older.path(".claude/CLAUDE.md").is_symlink());
}

#[cfg(unix)]
#[tokio::test]
async fn a_machine_that_cannot_see_the_exec_bit_does_not_take_it_away() {
    use std::os::unix::fs::PermissionsExt;
    let (mut main, here) = (Machine::new(), Machine::new());
    main.ctx.exec_unknown = true;
    let entry = "claude_instructions/rules/x.sh";
    for machine in [&main, &here] {
        machine.write(".claude/rules/x.sh", "echo 1");
    }
    let mode = |mode: u32| std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(here.path(".claude/rules/x.sh"), mode(0o755)).unwrap();
    std::fs::set_permissions(main.path(".claude/rules/x.sh"), mode(0o644)).unwrap();
    let both = compare(&here.snapshot(), &main.snapshot(), &BTreeMap::new());
    assert_eq!(both.here, both.main);
    main.write(".claude/rules/x.sh", "echo 2");
    assert!(applied(&here.take(&main, &[entry]).await[entry]));
    assert_eq!(here.text(".claude/rules/x.sh"), "echo 2");
    assert_eq!(std::fs::metadata(here.path(".claude/rules/x.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    let both = compare(&here.snapshot(), &main.snapshot(), &BTreeMap::new());
    assert_eq!(both.here, both.main);
}

fn hash_here(here: &Machine, entry: &str) -> Option<String> {
    let (item, _) = entry.split_once('/').unwrap();
    match snapshot(&here.ctx, &[item]).sides.get(entry) {
        Some(Side::Present(hash)) => Some(hash.clone()),
        _ => None,
    }
}

/// Uma entrada só, com o toque: a de `main`, ou apagada quando não há `main`.
async fn tap(here: &Machine, main: Option<&Machine>, entry: &str, claude: Option<&Path>) -> Outcome {
    let bundle = match main {
        Some(main) => pack(&main.ctx, &[entry.to_owned()].into()).unwrap(),
        None => {
            let mut bundle = Bundle::default();
            bundle.remove(entry);
            bundle
        }
    };
    let programs = claude.map(|path| ("claude".to_owned(), path.display().to_string())).into_iter().collect();
    let expected = [(entry.to_owned(), hash_here(here, entry))].into();
    run_entries(Apply::new(here.ctx.clone(), bundle, "prova", programs), expected).await.unwrap().outcomes[entry].clone()
}

fn erased(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Applied { stored: None, received: None, replaced: true })
}

#[cfg(unix)]
#[tokio::test]
async fn erasing_a_skill_also_takes_the_shared_folder_it_is_linked_to() {
    let here = Machine::new();
    let entry = "claude_skills/skills/x";
    for name in ["x", "outra"] {
        std::fs::create_dir_all(here.path(&format!(".agents/skills/{name}"))).unwrap();
        here.write(&format!(".agents/skills/{name}/SKILL.md"), "corpo");
    }
    std::fs::create_dir_all(here.path(".claude/skills")).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/x", here.path(".claude/skills/x")).unwrap();
    let before = hash_here(&here, entry);
    let mut bundle = Bundle::default();
    bundle.remove(entry);
    let apply = here.receive(&bundle, [(entry.to_owned(), before.clone())].into()).await;
    assert!(erased(&apply.outcomes[entry]), "{:?}", apply.outcomes);
    let gone = |path: &str| here.path(path).symlink_metadata().is_err();
    assert!(gone(".claude/skills/x") && gone(".agents/skills/x") && !gone(".agents/skills/outra"));
    // Link dos dois lados para uma pasta de fora: saem os links, a pasta fica.
    std::fs::create_dir_all(here.path("fora")).unwrap();
    here.write("fora/SKILL.md", "corpo");
    for link in [".claude/skills/fora", ".agents/skills/fora"] {
        std::os::unix::fs::symlink(here.path("fora"), here.path(link)).unwrap();
    }
    assert!(erased(&tap(&here, None, "claude_skills/skills/fora", None).await));
    assert!(gone(".claude/skills/fora") && gone(".agents/skills/fora") && !gone("fora/SKILL.md"));
    // O desfazer devolve a skill inteira a partir do backup.
    let (at, kept) = (here.path(".claude/skills/x"), apply.backups.join("files/.claude/skills/x"));
    hangar_config_bundle::apply::put_back(&here.ctx, &here.path("volta"), entry, &at, Some(&kept)).unwrap();
    assert_eq!((here.text(".claude/skills/x/SKILL.md").as_str(), hash_here(&here, entry)), ("corpo", before));
}

#[tokio::test]
async fn erasing_a_setting_takes_only_what_was_asked() {
    let here = Machine::new();
    let own = OWN_HOOKS.iter().find(|name| name.ends_with(".py")).unwrap();
    let hook = |command: &str| json!({"hooks": [{"type": "command", "command": command}]});
    let hangar = hook(&format!("python3 /x/{own}"));
    let hooks = json!({"Stop": [hook("echo meu"), hangar], "SessionEnd": [hook("echo fim")]});
    here.write(".claude/settings.json", json!({"env": {"A": "1", "B": "2"}, "hooks": hooks, "model": "opus"}));
    std::fs::write(&here.ctx.claude_json, json!({"mcpServers": {"x": {"command": "sh"}}}).to_string()).unwrap();
    for entry in ["claude_env/A", "claude_env/B", "claude_hooks/hooks:Stop", "claude_hooks/hooks:SessionEnd", "claude_settings/model", "claude_mcp/x"] {
        assert!(can_delete(entry));
        let outcome = tap(&here, None, entry, None).await;
        assert!(erased(&outcome), "{entry}: {outcome:?}");
        assert_eq!(hash_here(&here, entry), None);
    }
    let settings = read_json(&here.path(".claude/settings.json")).unwrap();
    assert_eq!(settings, json!({"env": {}, "hooks": {"Stop": [hangar]}}));
    assert_eq!(read_json(&here.ctx.claude_json).unwrap(), json!({"mcpServers": {}}));
    std::fs::create_dir_all(here.path(".codex")).unwrap();
    here.write(".codex/AGENTS.md", "regra");
    assert_eq!(tap(&here, None, "codex/AGENTS.md", None).await, Outcome::refused("config_sync_entry_unsupported"));
    assert_eq!(here.text(".codex/AGENTS.md"), "regra");
}

#[tokio::test]
async fn erasing_a_setting_also_takes_it_from_the_accounts_that_have_the_same_value() {
    let here = Machine::new();
    let (settings, claude) = (".claude/settings.json", json!({"mcpServers": {"x": {"command": "sh"}}}));
    here.write(settings, json!({"env": {"A": "1", "B": "2"}, "model": "opus"}));
    std::fs::write(&here.ctx.claude_json, claude.to_string()).unwrap();
    for name in ["igual", "propria"] {
        std::fs::create_dir_all(here.path(&format!(".claude-{name}"))).unwrap();
        here.write(&format!(".claude-{name}/.hangar-conta"), "");
    }
    here.write(".claude-igual/settings.json", json!({"env": {"A": "1", "B": "2"}, "model": "opus"}));
    here.write(".claude-igual/.claude.json", &claude);
    let own = (json!({"env": {"A": "outro"}, "model": "sonnet"}), json!({"mcpServers": {"x": {"command": "zsh"}}}));
    here.write(".claude-propria/settings.json", &own.0);
    here.write(".claude-propria/.claude.json", &own.1);
    for entry in ["claude_env/A", "claude_settings/model", "claude_mcp/x"] {
        assert!(erased(&tap(&here, None, entry, None).await), "{entry}");
    }
    let read = |path: &str| read_json(&here.path(path)).unwrap();
    assert_eq!(read(".claude-igual/settings.json"), json!({"env": {"B": "2"}}));
    assert_eq!(read(".claude-igual/.claude.json"), json!({"mcpServers": {}}));
    assert_eq!((read(".claude-propria/settings.json"), read(".claude-propria/.claude.json")), own);
}

#[tokio::test]
async fn a_busy_account_leaves_the_setting_everywhere_until_it_is_free() {
    let here = Machine::new();
    let settings = json!({"env": {"A": "1", "B": "2"}});
    here.write(".claude/settings.json", &settings);
    here.account("livre", &settings);
    here.account("ocupada", &settings);
    std::fs::create_dir_all(here.path(".claude-quebrada")).unwrap();
    here.write(".claude-quebrada/.hangar-conta", "");
    here.write(".claude-quebrada/settings.json", "quebrado");
    let all = [".claude", ".claude-livre", ".claude-ocupada"].map(|folder| format!("{folder}/settings.json"));
    let now = || all.clone().map(|path| read_json(&here.path(&path)).unwrap());
    // Uma sessão da conta está com o arquivo dela.
    let held = here.path(".claude-ocupada/settings.json.lock");
    std::fs::create_dir(&held).unwrap();
    let Outcome::Refused { code, detail: Some(detail) } = tap(&here, None, "claude_env/A", None).await else { panic!("apagou") };
    assert!(code == "config_sync_item_failed" && detail.starts_with("ocupada: "), "{code} {detail}");
    assert_eq!(now(), [(); 3].map(|()| settings.clone()));
    std::fs::remove_dir(&held).unwrap();
    assert!(erased(&tap(&here, None, "claude_env/A", None).await), "a conta ilegível não impede");
    assert_eq!(now(), [(); 3].map(|()| json!({"env": {"B": "2"}})));
    assert_eq!(here.text(".claude-quebrada/settings.json"), "quebrado");
}

#[tokio::test]
async fn the_accounts_get_the_setting_back_when_the_main_file_is_not_written() {
    let here = Machine::new();
    let settings = json!({"env": {"A": "1"}});
    here.write(".claude/settings.json", &settings);
    here.account("igual", &settings);
    // Um arquivo no lugar da pasta de backup: a gravação para depois de as contas já terem sido limpas.
    std::fs::create_dir_all(here.path(".hangar/config-sync/backups")).unwrap();
    here.write(".hangar/config-sync/backups/prova", "");
    assert_eq!(tap(&here, None, "claude_env/A", None).await, Outcome::refused("config_sync_item_failed"));
    for folder in [".claude", ".claude-igual"] {
        assert_eq!(read_json(&here.path(&format!("{folder}/settings.json"))).unwrap(), settings, "{folder}");
    }
}

#[test]
fn what_an_entry_does_is_short_and_without_credentials() {
    let here = Machine::new();
    std::fs::create_dir_all(here.path(".claude/skills/x")).unwrap();
    let long = "Faz uma coisa comprida. ".repeat(20);
    here.write(".claude/skills/x/SKILL.md", format!("---\ndescription: {long}\n---\ncorpo"));
    here.write(".claude/rules/a.md", &format!("# Usa a chave {}-fixture-abcdefghijklmnop", "sk"));
    here.write(".claude/rules/b.md", "");
    let found = snapshot(&here.ctx, &["claude_skills", "claude_instructions"]).about;
    let about = &found["claude_skills/skills/x"];
    assert!(about.starts_with("Faz uma coisa comprida.") && about.chars().count() <= 140, "{about}");
    assert!(!found[RULE].contains("abcdefghijklmnop"), "{}", found[RULE]);
    assert!(!found.contains_key("claude_instructions/rules/b.md"), "quem não diz nada fica sem");
}

#[test]
fn only_what_every_machine_can_erase_offers_to_delete() {
    for entry in ["engines/x", RULE, "claude_skills/skills/x", "claude_agents/agents/x.md", "claude_hooks/hooks/x.sh", "claude_plugins/plugin:x@y", "claude_mcp/x", "claude_settings/model"] {
        assert!(can_delete(entry), "{entry}");
    }
    for entry in ["codex/AGENTS.md", "claude_hooks/statusLine", "claude_hooks/ref:~/x.sh", "claude_plugins/marketplace:y", "claude_mcp/ref:~/x.sh", "claude_settings/env", "claude_accounts/x", "x"] {
        assert!(!can_delete(entry), "{entry}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_plugin_is_on_only_after_it_is_installed() {
    let (main, here) = (Machine::new(), Machine::new());
    for machine in [&main, &here] {
        std::fs::create_dir_all(machine.path(".claude/plugins")).unwrap();
    }
    let registry = ".claude/plugins/installed_plugins.json";
    main.write(".claude/settings.json", json!({"enabledPlugins": {"bom@loja": true, "ruim@loja": true}}));
    main.write(registry, json!({"plugins": {"bom@loja": [{"scope": "user"}], "ruim@loja": [{"scope": "user"}]}}));
    main.write(".claude/plugins/known_marketplaces.json", json!({"loja": {"source": {"source": "github", "repo": "dona/loja"}}}));
    here.write(".claude/settings.json", json!({"env": {"X": "valor-do-env"}, "enabledPlugins": {"bom@loja": true}}));
    // Só vale dentro de um projeto: aqui conta como não instalado.
    let project = json!({"plugins": {"bom@loja": [{"scope": "project"}]}});
    here.write(registry, &project);
    std::fs::write(&here.ctx.claude_json, json!({"mcpServers": {"x": {"headers": {"X": "valor-do-mcp"}}}}).to_string()).unwrap();
    let claude = here.path("claude");
    let script = format!(
        r#"#!/bin/sh
case "$2" in
install)
  if [ "$3" = ruim@loja ]; then echo 'sem acesso a https://dona:senha@git.example/loja com valor-do-env e valor-do-mcp' >&2; exit 1; fi
  printf '{{"plugins":{{"%s":[{{"scope":"project"}},{{"scope":"user"}}]}}}}' "$3" > '{0}' ;;
uninstall)
  if [ "$3" != --keep-data ]; then echo 'apagaria os dados' >&2; exit 1; fi
  printf '{{"plugins":{{"bom@loja":[{{"scope":"project"}}]}}}}' > '{0}' ;;
esac
"#,
        here.path(registry).display()
    );
    hangar_core::terminal_process::write_test_executable(&claude, script);
    let (good, bad) = ("claude_plugins/plugin:bom@loja", "claude_plugins/plugin:ruim@loja");
    assert_eq!(hash_here(&here, good), None);
    let untouched = Outcome::Applied { stored: None, received: None, replaced: false };
    assert_eq!(tap(&here, None, good, Some(&claude)).await, untouched, "a de projeto nunca é desinstalada");
    assert_eq!(read_json(&here.path(registry)).unwrap(), project);
    let Outcome::Refused { code, detail: Some(detail) } = tap(&here, Some(&main), bad, Some(&claude)).await else { panic!("instalou") };
    assert_eq!(code, "config_sync_plugin_failed");
    assert_eq!(detail, "sem acesso a https://*** com *** e ***");
    assert_eq!(hash_here(&here, bad), None, "continua como diferença");
    assert!(applied(&tap(&here, Some(&main), good, Some(&claude)).await));
    let enabled = || read_json(&here.path(".claude/settings.json")).unwrap()["enabledPlugins"].clone();
    assert_eq!(enabled(), json!({"bom@loja": true}));
    assert!(erased(&tap(&here, None, good, Some(&claude)).await));
    assert_eq!((enabled(), hash_here(&here, good)), (json!({}), None));
    assert_eq!(read_json(&here.path(registry)).unwrap(), project);
}

#[cfg(unix)]
#[tokio::test]
async fn a_private_marketplace_without_a_git_login_says_which_site_asks_for_it() {
    let (main, here) = (Machine::new(), Machine::new());
    for machine in [&main, &here] {
        std::fs::create_dir_all(machine.path(".claude/plugins")).unwrap();
    }
    main.write(".claude/plugins/known_marketplaces.json", json!({"loja": {"source": {"source": "git", "url": "https://git.example/grupo/loja.git"}}}));
    main.write(".claude/settings.json", json!({"enabledPlugins": {"bom@loja": true}}));
    main.write(".claude/plugins/installed_plugins.json", json!({"plugins": {"bom@loja": [{"scope": "user"}]}}));
    let claude = here.path("claude");
    // O Git diz qual site recusou; sem isso, é o da loja.
    for (said, site) in [
        ("Failed to clone: HTTPS authentication failed.", "git.example"),
        ("fatal: could not read Username for 'https://Outro.example:8443': terminal prompts disabled", "outro.example:8443"),
    ] {
        let script = format!("#!/bin/sh\nif [ \"$2\" = marketplace ]; then echo \"{said}\" >&2; else echo 'Plugin not found' >&2; fi\nexit 1\n");
        hangar_core::terminal_process::write_test_executable(&claude, script);
        let expected = Outcome::Refused { code: "config_sync_marketplace_login".into(), detail: Some(site.into()) };
        for entry in ["claude_plugins/marketplace:loja", "claude_plugins/plugin:bom@loja"] {
            assert_eq!(tap(&here, Some(&main), entry, Some(&claude)).await, expected, "{entry}");
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_old_claude_that_would_erase_the_plugin_data_does_not_uninstall() {
    let here = Machine::new();
    std::fs::create_dir_all(here.path(".claude/plugins")).unwrap();
    let settings = json!({"enabledPlugins": {"bom@loja": true}});
    here.write(".claude/settings.json", &settings);
    here.account("igual", &settings);
    here.write(".claude/plugins/installed_plugins.json", json!({"plugins": {"bom@loja": [{"scope": "user"}]}}));
    let (claude, ran) = (here.path("claude"), here.path("desinstalou"));
    let script = format!(
        r#"#!/bin/sh
if [ "$3" = --keep-data ]; then echo "error: unknown option '--keep-data'" >&2; exit 1; fi
: > '{}'
"#,
        ran.display()
    );
    hangar_core::terminal_process::write_test_executable(&claude, script);
    let plugin = "claude_plugins/plugin:bom@loja";
    assert_eq!(tap(&here, None, plugin, Some(&claude)).await, Outcome::refused("config_sync_claude_outdated"));
    assert!(!ran.exists() && hash_here(&here, plugin).is_some());
    assert_eq!(read_json(&here.path(".claude-igual/settings.json")).unwrap(), settings, "a conta continua com o plugin que ficou");
}

#[cfg(unix)]
#[tokio::test]
async fn a_plugin_does_not_replace_the_marketplace_of_the_same_name() {
    let shop = |repo: &str| json!({"loja": {"source": {"source": "github", "repo": repo}}});
    let main = Machine::new();
    std::fs::create_dir_all(main.path(".claude/plugins")).unwrap();
    main.write(".claude/plugins/known_marketplaces.json", shop("dona/loja"));
    main.write(".claude/settings.json", json!({"enabledPlugins": {"bom@loja": true}, "extraKnownMarketplaces": shop("dona/loja")}));
    main.write(".claude/plugins/installed_plugins.json", json!({"plugins": {"bom@loja": [{"scope": "user"}]}}));
    // A daqui pode estar só no registro do programa, ou só nos ajustes: aí ela ainda não foi baixada, e é a daqui que se baixa.
    for (registry, settings, downloaded) in [(shop("outra/loja"), json!({}), None), (json!({}), json!({"extraKnownMarketplaces": shop("outra/loja")}), Some("outra/loja\n"))] {
        let here = Machine::new();
        std::fs::create_dir_all(here.path(".claude/plugins")).unwrap();
        here.write(".claude/plugins/known_marketplaces.json", &registry);
        here.write(".claude/settings.json", &settings);
        let (claude, added) = (here.path("claude"), here.path("adicionou"));
        let script = format!("#!/bin/sh\nif [ \"$2\" = marketplace ]; then echo \"$4\" >> '{}'; fi\n", added.display());
        hangar_core::terminal_process::write_test_executable(&claude, script);
        tap(&here, Some(&main), "claude_plugins/plugin:bom@loja", Some(&claude)).await;
        let now = read_json(&here.path(".claude/settings.json")).unwrap();
        assert_eq!((now.get("extraKnownMarketplaces"), &now["enabledPlugins"]), (settings.get("extraKnownMarketplaces"), &json!({"bom@loja": true})));
        assert_eq!(std::fs::read_to_string(&added).ok().as_deref(), downloaded);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_marketplace_asked_by_itself_arrives_even_out_of_the_settings() {
    let (main, here) = (Machine::new(), Machine::new());
    std::fs::create_dir_all(main.path(".claude/plugins")).unwrap();
    main.write(".claude/settings.json", json!({"enabledPlugins": {"bom@loja": true}}));
    main.write(".claude/plugins/installed_plugins.json", json!({"plugins": {"bom@loja": [{"scope": "user"}]}}));
    main.write(".claude/plugins/known_marketplaces.json", json!({"loja": {"source": {"source": "github", "repo": "dona/loja"}}}));
    let claude = here.path("claude");
    hangar_core::terminal_process::write_test_executable(&claude, "#!/bin/sh\nexit 0\n");
    let loja = "claude_plugins/marketplace:loja";
    assert!(hash_here(&main, loja).is_some(), "aparece como diferença");
    let outcome = tap(&here, Some(&main), loja, Some(&claude)).await;
    assert!(applied(&outcome), "{outcome:?}");
    assert_eq!(hash_here(&here, loja), hash_here(&main, loja));
}

#[test]
fn what_claude_downloads_by_itself_is_not_compared_and_a_local_address_is_marked() {
    let machine = Machine::new();
    for path in [".claude/skills/synced/conta/x", ".claude/skills/minha"] {
        std::fs::create_dir_all(machine.path(path)).unwrap();
        machine.write(&format!("{path}/SKILL.md"), "1");
    }
    let env = json!({"PROXY": "http://127.0.0.1:8080", "HOST": "localhost:11434", "PORTAL": "https://x.example", "COR": "azul"});
    machine.write(".claude/settings.json", json!({"env": env}));
    let mcp = json!({"perto": {"command": "npx", "args": ["remoto", "--url=http://localhost:3000/mcp?transport=sse"]}, "longe": {"type": "http", "url": "https://x.example/mcp"}});
    machine.write(".claude.json", json!({"mcpServers": mcp}));
    let shown = snapshot(&machine.ctx, &["claude_skills", "claude_env", "claude_mcp"]);
    let skills: Vec<&String> = shown.sides.keys().filter(|entry| entry.starts_with("claude_skills/")).collect();
    assert_eq!(skills, ["claude_skills/skills/minha"]);
    assert_eq!(shown.local.iter().collect::<Vec<_>>(), ["claude_env/HOST", "claude_env/PROXY", "claude_mcp/perto"]);
}

#[cfg(unix)]
#[test]
fn a_script_of_one_side_shows_only_when_nobody_listed_brings_it() {
    const HOOK: &str = "claude_hooks/hooks:Stop";
    const GATE: &str = "claude_hooks/ref:⟦HOME⟧/bin/gate.sh";
    const WATCH: &str = "claude_hooks/ref:⟦HOME⟧/bin/watch.sh";
    let machine = |events: &[(&str, &str)], gate: bool| {
        let machine = Machine::new();
        std::fs::create_dir_all(machine.path("bin")).unwrap();
        std::fs::create_dir_all(machine.path(".claude/hooks")).unwrap();
        std::fs::create_dir_all(machine.path(".claude/docs/guias")).unwrap();
        machine.write(".claude/docs/guia.md", "guia");
        machine.write(".claude/docs/guias/a.md", "guia");
        machine.write("bin/watch.sh", "echo 1");
        machine.write(".claude/hooks/aviso.sh", "echo 1");
        machine.write(".claude/hooks/.oculto.sh", "echo 1");
        if gate {
            machine.write("bin/gate.sh", "echo 1");
        }
        let hooks: serde_json::Map<String, Value> = events
            .iter()
            .map(|(event, script)| {
                let command = machine.path(script).display().to_string();
                ((*event).to_owned(), json!([{"hooks": [{"type": "command", "command": command}]}]))
            })
            .collect();
        machine.write(".claude/settings.json", json!({"hooks": hooks}));
        snapshot(&machine.ctx, &["claude_hooks"])
    };
    let shown = |here: &Snapshot, main: &Snapshot, ignored: &[&str], coming: &[&str]| -> Vec<String> {
        let compared = compare(here, main, &BTreeMap::new());
        let mut decided = plan(&compared.here, &MainView { sides: &compared.main, released: &compared.released }, &State::default());
        decided.differences.retain(|found| !ignored.contains(&found.entry.as_str()) && !coming.contains(&found.entry.as_str()));
        decided.releases = coming.iter().map(|entry| ((*entry).to_owned(), ReleaseAction::Take, 1)).collect();
        let ignored = ignored.iter().map(|entry| ((*entry).to_owned(), (None, None))).collect();
        hide_carried(&mut decided, here, main, &compared, &ignored);
        decided.differences.into_iter().map(|found| found.entry).collect()
    };
    let gate = ("Stop", "bin/gate.sh");
    let (with, without) = (machine(&[gate], true), machine(&[], false));
    assert_eq!(shown(&with, &without, &[], &[]), [HOOK], "o hook leva o script");
    assert_eq!(shown(&without, &with, &[], &[]), [HOOK], "nos dois sentidos");
    assert!(shown(&with, &without, &[HOOK], &[]).is_empty(), "deixado o hook, ninguém usaria o script");
    assert!(shown(&without, &with, &[], &[HOOK]).is_empty(), "o hook já está a caminho");
    let compared = compare(&without, &with, &BTreeMap::new());
    let state = State { first_done: ["claude_hooks".to_owned()].into(), ..State::default() };
    let mut decided = plan(&compared.here, &MainView { sides: &compared.main, released: &compared.released }, &state);
    assert_eq!(decided.led, [HOOK, GATE]);
    hide_carried(&mut decided, &without, &with, &compared, &BTreeMap::new());
    assert_eq!(decided.led, [HOOK], "o que vem sozinho também leva o script");
    // Outro hook difere, mas não é ele que usa o script que falta.
    let broken = machine(&[gate], false);
    let other = machine(&[gate, ("Start", "bin/watch.sh")], true);
    assert_eq!(shown(&other, &broken, &[], &[]), ["claude_hooks/hooks:Start", GATE]);
    assert!(!shown(&other, &broken, &[], &[]).iter().any(|entry| entry == WATCH));
    // O arquivo de `hooks/` e o guia solto já têm linha própria; o oculto e o guia de subpasta não.
    let own = machine(
        &[("Stop", ".claude/hooks/aviso.sh"), ("Start", ".claude/hooks/.oculto.sh"), ("SessionStart", ".claude/docs/guia.md"), ("SessionEnd", ".claude/docs/guias/a.md")],
        false,
    );
    let refs: Vec<&String> = own.sides.keys().filter(|entry| entry.contains("/ref:")).collect();
    assert_eq!(refs, ["claude_hooks/ref:⟦CLAUDE⟧/docs/guias/a.md", "claude_hooks/ref:⟦CLAUDE⟧/hooks/.oculto.sh"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_does_not_replace_a_script_that_differs_or_was_left_as_it_is() {
    let main = Machine::new();
    let script = ".claude/skills/x/scripts/run.sh";
    let (hook, skill) = ("claude_hooks/hooks:Stop", "claude_skills/skills/x");
    std::fs::create_dir_all(main.path(".claude/skills/x/scripts")).unwrap();
    main.write(script, "da principal");
    let command = main.path(script).display().to_string();
    main.write(".claude/settings.json", json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": command}]}]}}));
    let refused = Outcome::Refused { code: "config_sync_script_differs".into(), detail: Some(format!("~/{script}")) };

    let edited = Machine::new();
    std::fs::create_dir_all(edited.path(".claude/skills/x/scripts")).unwrap();
    edited.write(script, "daqui");
    assert_eq!(tap(&edited, Some(&main), hook, None).await, refused);
    assert_eq!((edited.text(script).as_str(), hash_here(&edited, hook)), ("daqui", None));
    edited.write(script, "da principal");
    assert!(applied(&tap(&edited, Some(&main), hook, None).await));

    let left = Machine::new();
    let pair = (None, Some("o hash da principal".to_owned()));
    hangar_main_machine::update_state(left.home.path(), |state| state.ignored.insert(skill.to_owned(), pair)).unwrap();
    assert_eq!(tap(&left, Some(&main), hook, None).await, refused);
    assert!(!left.path(script).exists() && hash_here(&left, hook).is_none());

    // Quem não tem o script nem decidiu nada sobre ele o recebe junto.
    let fresh = Machine::new();
    assert!(applied(&tap(&fresh, Some(&main), hook, None).await));
    assert_eq!(fresh.text(script), "da principal");
}

/// Desfaz o que chegou em `entry`, que antes não existia aqui; `seen` é o que quem pede viu na entrada.
#[cfg(unix)]
async fn undo(here: &Machine, entry: &str, seen: Option<String>, claude: &Path, change: impl FnOnce(&mut Bundle)) -> Outcome {
    let mut bundle = Bundle { restoring: true, ..Bundle::default() };
    bundle.remove(entry);
    change(&mut bundle);
    let programs = [("claude".to_owned(), claude.display().to_string())].into();
    run_entries(Apply::new(here.ctx.clone(), bundle, "volta", programs), [(entry.to_owned(), seen)].into()).await.unwrap().outcomes[entry].clone()
}

#[cfg(unix)]
#[tokio::test]
async fn what_changed_while_the_undo_waited_its_turn_stays() {
    let here = Machine::new();
    std::fs::create_dir_all(here.path(".claude/plugins")).unwrap();
    let shop = json!({"loja": {"source": {"source": "github", "repo": "dona/loja"}}});
    here.write(".claude/plugins/known_marketplaces.json", &shop);
    here.write(".claude/plugins/installed_plugins.json", json!({"plugins": {"bom@loja": [{"scope": "user"}]}}));
    let hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "echo meu"}]}]});
    let settings = json!({"env": {"A": "1"}, "model": "opus", "hooks": hooks, "enabledPlugins": {"bom@loja": true}});
    here.write(".claude/settings.json", &settings);
    here.write(".claude.json", json!({"mcpServers": {"x": {"command": "sh"}}}));
    let (claude, ran) = (here.path("claude"), here.path("rodou"));
    hangar_core::terminal_process::write_test_executable(&claude, format!("#!/bin/sh\n: > '{}'\n", ran.display()));
    let entries = ["claude_env/A", "claude_settings/model", "claude_mcp/x", "claude_hooks/hooks:Stop", "claude_plugins/plugin:bom@loja", "claude_plugins/marketplace:loja"];
    for entry in entries {
        for seen in [Some("outro".to_owned()), None] {
            assert_eq!(undo(&here, entry, seen, &claude, |_| {}).await, Outcome::Stale, "{entry}");
        }
    }
    assert_eq!(read_json(&here.path(".claude/settings.json")).unwrap(), settings);
    assert!(hash_here(&here, "claude_mcp/x").is_some() && !ran.exists());
    for entry in &entries[..4] {
        assert!(erased(&undo(&here, entry, hash_here(&here, entry), &claude, |_| {}).await), "{entry}");
    }
    // A loja que nenhum plugin usa não está no retrato, e ainda assim só sai se for a que o lote deixou.
    here.write(".claude/settings.json", json!({}));
    here.write(".claude/plugins/installed_plugins.json", json!({"plugins": {}}));
    let loja = "claude_plugins/marketplace:loja";
    assert_eq!(hash_here(&here, loja), None);
    assert_eq!(undo(&here, loja, Some("outra".to_owned()), &claude, |_| {}).await, Outcome::Stale);
    assert!(!ran.exists());
    let seen = super::export::marketplace_hash(&here.ctx.roots, "loja").unwrap();
    assert!(erased(&undo(&here, loja, seen, &claude, |_| {}).await) && ran.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn undoing_only_switches_off_what_was_already_installed_and_spares_who_had_it() {
    let here = Machine::new();
    std::fs::create_dir_all(here.path(".claude/plugins")).unwrap();
    let on = json!({"enabledPlugins": {"bom@loja": true}});
    here.write(".claude/settings.json", &on);
    here.write(".claude/plugins/installed_plugins.json", json!({"plugins": {"bom@loja": [{"scope": "user"}]}}));
    here.write(".claude/plugins/known_marketplaces.json", json!({"loja": {"source": {"source": "github", "repo": "dona/loja"}}}));
    here.write(".claude.json", json!({"mcpServers": {"x": {"command": "sh"}}}));
    for name in ["dona", "espelho"] {
        std::fs::create_dir_all(here.path(&format!(".claude-{name}"))).unwrap();
        here.write(&format!(".claude-{name}/.hangar-conta"), "");
        here.write(&format!(".claude-{name}/settings.json"), &on);
        here.write(&format!(".claude-{name}/.claude.json"), json!({"mcpServers": {"x": {"command": "sh"}}}));
    }
    let (claude, ran) = (here.path("claude"), here.path("rodou"));
    hangar_core::terminal_process::write_test_executable(&claude, format!("#!/bin/sh\n: > '{}'\n", ran.display()));
    let (plugin, server) = ("claude_plugins/plugin:bom@loja", "claude_mcp/x");
    for entry in [plugin, server] {
        let outcome = undo(&here, entry, hash_here(&here, entry), &claude, |bundle| {
            (bundle.installed, bundle.spared) = (true, ["dona".to_owned()].into());
        });
        assert!(erased(&outcome.await), "{entry}");
    }
    assert!(!ran.exists(), "o plugin que já estava instalado não sai");
    let read = |path: &str| read_json(&here.path(path)).unwrap();
    assert_eq!((read(".claude/settings.json"), read(".claude.json")), (json!({"enabledPlugins": {}}), json!({"mcpServers": {}})));
    assert_eq!((read(".claude-dona/settings.json"), read(".claude-dona/.claude.json")), (on, json!({"mcpServers": {"x": {"command": "sh"}}})));
    assert_eq!((read(".claude-espelho/settings.json"), read(".claude-espelho/.claude.json")), (json!({"enabledPlugins": {}}), json!({"mcpServers": {}})));
}

/// Um Codex com o que a integração levou do Claude da máquina (`projected`) e o que a pessoa pôs nele.
fn codex_with(machine: &Machine, config: &str, projected: Value) {
    let registry = super::export::codex_registry(&machine.ctx.roots).unwrap();
    std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
    std::fs::write(registry, projected.to_string()).unwrap();
    std::fs::create_dir_all(machine.path(".codex")).unwrap();
    machine.write(".codex/config.toml", config);
}

#[test]
fn what_each_machine_puts_in_its_own_codex_is_not_a_difference() {
    let (one, other) = (Machine::new(), Machine::new());
    let mine = "[mcp_servers.meu]\ncommand = \"sh\"\n";
    let local = "[mcp_servers.x]\nurl = \"https://x.example\"\n[mcp_servers.node_repl]\ncommand = \"/a\"\n[shell_environment_policy.set]\nA = \"1\"\n";
    codex_with(&one, &format!("{mine}{local}"), json!({"mcp_servers": {"x": {}}}));
    codex_with(&other, &format!("{mine}[shell_environment_policy.set]\nB = \"2\"\n"), json!({}));
    let sides = |machine: &Machine| snapshot(&machine.ctx, &["codex"]).sides;
    assert_eq!(sides(&one).keys().collect::<Vec<_>>(), ["codex/config:mcp_servers"]);
    assert_eq!(sides(&one), sides(&other));
    // O mesmo servidor, posto pela pessoa no Codex, é dela.
    codex_with(&other, &format!("{mine}{local}"), json!({}));
    assert_ne!(sides(&one), sides(&other));
}

#[test]
fn what_arrives_in_codex_keeps_what_this_machine_put_there() {
    let here = Machine::new();
    codex_with(&here, "", json!({"mcp_servers": {"x": {}}}));
    let local = super::export::CodexLocal::read(&here.ctx.roots).unwrap();
    let policy = "shell_environment_policy";
    let current = json!({"inherit": "core", "set": {"A": "1"}});
    assert_eq!(local.joined(policy, &current, &json!({"inherit": "all", "set": {"A": "de lá", "B": "2"}}), false), json!({"inherit": "all", "set": {"A": "1"}}));
    assert_eq!(local.joined(policy, &current, &Value::Null, true), json!({"set": {"A": "1"}}));
    assert_eq!(local.joined(policy, &json!({"inherit": "core"}), &Value::Null, true), Value::Null);
    let current = json!({"x": {"url": "daqui"}, "velho": {}});
    let arriving = json!({"x": {"url": "de lá"}, "meu": {}});
    assert_eq!(local.joined("mcp_servers", &current, &arriving, false), json!({"x": {"url": "daqui"}, "velho": {}, "meu": {}}));
    assert_eq!(local.joined("mcp_servers", &current, &arriving, true), json!({"x": {"url": "daqui"}, "meu": {}}));
    assert_eq!(local.joined("model", &json!("a"), &json!("b"), false), json!("b"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_given_back_keeps_the_script_that_is_here_and_brings_the_one_that_is_missing() {
    let here = Machine::new();
    std::fs::create_dir_all(here.path("bin")).unwrap();
    let hook = "claude_hooks/hooks:Stop";
    let group = |name: &str| json!({"hooks": [{"type": "command", "command": here.path(&format!("bin/{name}.sh")).display().to_string()}]});
    let before = json!({"hooks": {"Stop": [group("fica"), group("falta")]}});
    here.write(".claude/settings.json", &before);
    for name in ["fica", "falta"] {
        here.write(&format!("bin/{name}.sh"), "de antes");
    }
    let mut bundle = super::entries::keep(&here.ctx, hook).unwrap();
    bundle.restoring = true;
    here.write("bin/fica.sh", "editado depois");
    std::fs::remove_file(here.path("bin/falta.sh")).unwrap();
    here.write(".claude/settings.json", json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "echo do lote"}]}]}}));
    let expected = [(hook.to_owned(), hash_here(&here, hook))].into();
    let outcome = run_entries(Apply::new(here.ctx.clone(), bundle, "volta", Default::default()), expected).await.unwrap().outcomes[hook].clone();
    assert!(applied(&outcome), "{outcome:?}");
    assert_eq!(read_json(&here.path(".claude/settings.json")).unwrap(), before);
    assert_eq!((here.text("bin/fica.sh").as_str(), here.text("bin/falta.sh").as_str()), ("editado depois", "de antes"));
}
