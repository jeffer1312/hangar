//! Duas pastas pessoais de verdade, do retrato ao resultado por entrada. O cadastro de chaves e os ajustes de sessão têm
//! dono no servidor, e as provas deles ficam lá.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use hangar_main_machine::{MainView, Side, State, plan};
use serde_json::{Map, Value, json};

use super::{
    apply::Apply,
    apply_run::run_entries,
    bundle::{Bundle, Outcome},
    entries::{Snapshot, compare, note_resets, pack, snapshot},
    export::{Context, read_json},
    paths::Roots,
    portable::reset_hash,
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
    }
    fn text(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap()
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
    let remove = ["notify_finished", "llm_api_key"].map(str::to_owned).into();
    note_resets(main.home.path(), &Map::new(), &remove).unwrap();
    let reset = Side::Present(reset_hash());
    let sides = main.snapshot().sides;
    assert_eq!((sides.get(entry), sides.len()), (Some(&reset), 1), "serviço com chave não entra");
    assert!(applied(&here.take(&main, &[entry]).await[entry]));
    assert_eq!(here.prefs(), json!({}));
    assert_eq!(here.snapshot().sides.get(entry), Some(&reset));
    note_resets(main.home.path(), json!({"notify_finished": true}).as_object().unwrap(), &BTreeSet::new()).unwrap();
    assert!(main.snapshot().sides.is_empty());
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
