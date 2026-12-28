//! Sessão da bancada (`bench_env`): o comando e o ambiente que o Hangar monta para o `claude -p` e para o
//! `codex app-server` sem terminal. O ambiente limpo tira o que é do usuário (MCP, plugins, skills, hooks, memória)
//! e deixa o que é do repositório; nenhum `claude` ou `codex` real roda.
use hangar_accounts_service::accounts::environment::AccountEnvironment;
use hangar_runtime::runtime::{claude_launch, codex_launch, codex_sidecar};
use hangar_runtime::session_open::claude::PluginBridge;
use hangar_runtime::session_open::{BenchEnv, record};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const SID: &str = "22222222-2222-4222-8222-222222222222";

fn environment(home: &Path, extra: &[(&str, &str)]) -> AccountEnvironment {
    let mut map: BTreeMap<String, String> = [("HOME", home.to_string_lossy().into_owned()), ("PATH", "/usr/bin:/bin".into())]
        .into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    map.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
    AccountEnvironment::from_map(map)
}

fn has_pair(program: &[String], flag: &str, value: &str) -> bool { program.windows(2).any(|w| w[0] == flag && w[1] == value) }

/// O `claude -p` da bancada limpa: só o `settings.json` do projeto, sem plugin, MCP vazio estrito, sem as escolhas
/// de plugins da conversa e com a memória automática desligada, mesmo com a memória do Hangar ligada no servidor.
#[test]
fn the_clean_claude_launch_drops_what_belongs_to_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let cwd = home.join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    hangar_memory::settings::set(&home.join(".hangar"), true).unwrap();
    let env = environment(&home, &[("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "0")]);
    let roots = [home.join("plugins/hangar").to_string_lossy().into_owned()];
    let bridge = PluginBridge { port: 8765, secret: "segredo".into() };
    let launch = |bench: Option<&str>| {
        let mut meta = json!({"name": "b1", "key": "ab".repeat(16), "cwd": cwd, "session_id": SID, "permission_mode": "bypassPermissions",
            "claude_settings": {"enabledPlugins": {"x@y": true}}});
        if let Some(bench) = bench { meta["bench_env"] = json!(bench); }
        let spec = record::claude_from_meta(&meta, "b1", 0.0).unwrap();
        let ctx = claude_launch::Context { env: &env, runtime_config: &Value::Null, plugin_roots: &roots, bridge: Some(&bridge),
            engine_route: None, fast: false, display: &[] };
        claude_launch::plan(&spec, &meta, &ctx).unwrap()
    };

    let clean = launch(Some("clean"));
    assert!(has_pair(&clean.program, "--setting-sources", "project,local"), "{:?}", clean.program);
    assert!(!clean.program.iter().any(|a| a == "--plugin-dir" || a == "--settings"), "{:?}", clean.program);
    assert!(clean.program.iter().any(|a| a == "--strict-mcp-config"), "{:?}", clean.program);
    assert!(has_pair(&clean.program, "--mcp-config", r#"{"mcpServers":{}}"#), "{:?}", clean.program);
    assert!(has_pair(&clean.program, "--permission-mode", "bypassPermissions"), "a permissão total continua");
    assert_eq!(clean.env.get("CLAUDE_CODE_DISABLE_AUTO_MEMORY").map(String::as_str), Some("1"));
    assert!(!clean.env.contains_key("HANGAR_MEMORY_BETA"), "o limpo não liga a memória do Hangar");
    assert!(!clean.env.contains_key("HANGAR_PLUGIN_URL") && clean.env["HANGAR_CLAUDE_SETTINGS"].is_empty());
    assert_eq!(clean.env.get("HANGAR_JEV").map(String::as_str), Some("off"));

    // Sem memória: o ambiente do usuário inteiro, só com a memória automática e a do Hangar desligadas.
    let no_memory = launch(Some("user_no_memory"));
    assert!(has_pair(&no_memory.program, "--setting-sources", "user,project,local"), "{:?}", no_memory.program);
    assert!(no_memory.program.iter().any(|a| a == "--plugin-dir") && no_memory.program.iter().any(|a| a == "--settings"));
    assert!(!no_memory.program.iter().any(|a| a == "--strict-mcp-config"), "{:?}", no_memory.program);
    assert_eq!(no_memory.env.get("CLAUDE_CODE_DISABLE_AUTO_MEMORY").map(String::as_str), Some("1"));
    assert!(!no_memory.env.contains_key("HANGAR_MEMORY_BETA"), "a memória do Hangar injeta notas antigas pelos hooks");
    assert!(!no_memory.env.contains_key("HANGAR_PREVIOUS_AUTO_MEMORY"));
    assert!(no_memory.env.contains_key("HANGAR_PLUGIN_URL") && !no_memory.env["HANGAR_CLAUDE_SETTINGS"].is_empty());

    // O ambiente do usuário e a sessão normal sobem como sempre; só a memória do Hangar fica fora de toda bancada.
    for bench in [Some("user"), None] {
        let normal = launch(bench);
        assert!(has_pair(&normal.program, "--setting-sources", "user,project,local"), "{bench:?}");
        assert!(normal.program.iter().any(|a| a == "--plugin-dir") && normal.program.iter().any(|a| a == "--settings"), "{bench:?}");
        assert!(!normal.program.iter().any(|a| a == "--strict-mcp-config"), "{bench:?}");
        let hangar_memory = if bench.is_some() { None } else { Some("1") };
        assert_eq!(normal.env.get("HANGAR_MEMORY_BETA").map(String::as_str), hangar_memory, "{bench:?}");
    }
}

/// A marca vive no registro e volta no spec que relança a sessão, mesmo com um sidecar que não a tem.
#[test]
fn the_bench_mark_survives_a_relaunch_from_the_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let meta = json!({"name": "b1", "key": "cd".repeat(16), "cwd": "/work", "session_id": SID, "bench_env": "clean"});
    let spec = record::claude_from_meta(&meta, "b1", 1.0).unwrap();
    assert_eq!(spec.bench_env, Some(BenchEnv::Clean));
    record::write(dir.path(), &spec).unwrap();
    let mut bare = meta.clone();
    bare.as_object_mut().unwrap().remove("bench_env");
    assert_eq!(record::claude_live(dir.path(), &bare, "b1").unwrap().bench_env, Some(BenchEnv::Clean));
}

/// O `codex app-server` da bancada limpa: as `-c` medidas, cada MCP do `config.toml` e cada skill do usuário
/// desligados (pelo caminho do atalho e pelo real), as do `.system` ficam, e nada do padrão do Hangar (1M de
/// contexto, hooks da memória, MCP `hangar` com a chave). Fora do pool, e com a falta dita na abertura.
#[cfg(unix)]
#[test]
fn the_clean_codex_launch_turns_off_the_user_config_and_says_what_stayed() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let codex = home.join(".codex");
    let skill = |root: &Path, name: &str| { std::fs::create_dir_all(root.join(name)).unwrap(); std::fs::write(root.join(name).join("SKILL.md"), "x").unwrap(); };
    skill(&codex.join("skills"), "minha");
    skill(&codex.join("skills/.system"), "imagegen");
    skill(&codex.join("skills/grupo"), "funda");
    skill(&home.join(".agents/skills"), "agente");
    skill(&home.join("fora"), "atalho");
    std::os::unix::fs::symlink(home.join("fora/atalho"), codex.join("skills/atalho")).unwrap();
    std::fs::write(codex.join("config.toml"), "[mcp_servers.alpha]\ncommand = \"x\"\n\n[mcp_servers.hangar]\nurl = \"http://127.0.0.1:8765/mcp/\"\n").unwrap();
    std::fs::write(codex.join("AGENTS.md"), "instruções globais").unwrap();
    let sidecars = codex_sidecar::dir(&home);
    std::fs::create_dir_all(&sidecars).unwrap();
    let base = environment(&home, &[]);
    let meta = |bench: Option<&str>| {
        let mut meta = json!({"name": "b1", "key": "k1", "permission_mode": "Full Access", "codex_home": codex});
        if let Some(bench) = bench { meta["bench_env"] = json!(bench); }
        meta
    };

    let clean = codex_launch::launch_env(&base, &sidecars, &meta(Some("clean"))).unwrap().program;
    for flag in ["features.memories=false", "features.external_agent_memory_import=false", "features.hooks=false", "features.apps=false",
        "features.plugins=false", "developer_instructions=\"\"", "project_doc_fallback_filenames=[]", "mcp_servers.alpha.enabled=false",
        "mcp_servers.hangar.enabled=false", "sandbox_mode=\"danger-full-access\"", "approval_policy=\"never\""] {
        assert!(has_pair(&clean, "-c", flag), "{flag}: {clean:?}");
    }
    let skills = clean.iter().find(|a| a.starts_with("skills.config=")).expect("skills do usuário desligadas");
    for path in [codex.join("skills/minha/SKILL.md"), codex.join("skills/grupo/funda/SKILL.md"), home.join(".agents/skills/agente/SKILL.md"),
        codex.join("skills/atalho/SKILL.md"), home.join("fora/atalho/SKILL.md")] {
        assert!(skills.contains(&format!("{{path=\"{}\",enabled=false}}", path.display())), "{}: {skills}", path.display());
    }
    assert!(!skills.contains(".system"), "as skills do Codex ficam: {skills}");
    assert!(!clean.iter().any(|a| a.starts_with("model_context_window")), "o 1M é padrão do Hangar, não do Codex");

    let config = codex_launch::thread_config(&meta(Some("clean"))).unwrap();
    assert!(!config.keys().any(|key| key.starts_with("mcp_servers.hangar")), "o MCP hangar está desligado: {config:?}");
    assert!(codex_launch::thread_config(&meta(None)).unwrap().contains_key("mcp_servers.hangar.http_headers.X-Hangar-Key"));

    let refused = codex_launch::pool_launch_env(&base, &sidecars, &meta(Some("clean"))).unwrap_err();
    assert_eq!(refused.code, "launch_bench_clean_pool", "as `-c` são do processo: nunca o app-server compartilhado");
    assert!(codex_launch::bench_clean(&meta(Some("clean"))) && !codex_launch::bench_clean(&meta(Some("user"))));
    let (left_on, removed) = codex_launch::clean_gaps(&codex);
    assert_eq!((left_on, removed), (vec!["codex_global_instructions".to_owned(), "codex_user_config".to_owned()], vec!["codex_project_hooks"]));
    let (left_on, removed) = codex_launch::clean_gaps(&home.join("vazio"));
    assert!(left_on.is_empty() && removed == ["codex_project_hooks"]);

    // Sem memória: as `-c` do ambiente do usuário mais as duas da memória, e fora do pool (as `-c` são do processo).
    let no_memory = codex_launch::launch_env(&base, &sidecars, &meta(Some("user_no_memory"))).unwrap().program;
    for flag in ["features.memories=false", "features.external_agent_memory_import=false"] {
        assert!(has_pair(&no_memory, "-c", flag), "{flag}: {no_memory:?}");
    }
    assert!(no_memory.iter().any(|a| a.starts_with("model_context_window")), "o resto do ambiente do usuário fica: {no_memory:?}");
    assert!(!no_memory.iter().any(|a| a == "features.hooks=false" || a.starts_with("skills.config") || a.starts_with("mcp_servers.")),
        "{no_memory:?}");
    assert!(codex_launch::thread_config(&meta(Some("user_no_memory"))).unwrap().contains_key("mcp_servers.hangar.http_headers.X-Hangar-Key"),
        "o MCP hangar do usuário fica");
    let refused = codex_launch::pool_launch_env(&base, &sidecars, &meta(Some("user_no_memory"))).unwrap_err();
    assert_eq!(refused.code, "launch_bench_clean_pool", "a mesma recusa do limpo");
    assert!(!codex_launch::shared_pool("codex", &meta(Some("user_no_memory")), true));

    for bench in [Some("user"), None] {
        let normal = codex_launch::launch_env(&base, &sidecars, &meta(bench)).unwrap().program;
        assert!(!normal.iter().any(|a| a.starts_with("skills.config")), "{bench:?}: {normal:?}");
        let features: Vec<_> = normal.iter().filter(|a| a.starts_with("features.")).collect();
        assert_eq!(features, ["features.tool_suggest=false"], "{bench:?}");
        assert!(normal.iter().any(|a| a.starts_with("model_context_window")), "{bench:?}");
    }
}

/// O envelope da sessão da bancada isolada: some o pedido e o histórico de todos os harnesses; no Claude volta a pasta
/// da conversa da execução, no Codex a execução ganha um `CODEX_HOME` de atalhos; o Antigravity vê o histórico dele.
/// Sem `bench_isolation`, nada muda. O Codex isolado sobe num app-server só dele.
#[test]
fn the_isolated_bench_session_gets_an_envelope_per_harness() {
    use hangar_runtime::runtime::bench_isolation;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    for sub in [".claude/projects/-outra", ".codex/sessions/2026", ".gemini/antigravity-cli/conversations", "w/agent"] {
        std::fs::create_dir_all(home.join(sub)).unwrap();
    }
    std::fs::write(home.join(".codex/auth.json"), "{}").unwrap();
    let cwd = home.join("w/agent");
    let isolation = json!({"copy": cwd, "scratch": home.join("w/scratch"), "history": home.join("b/harness"), "hide": [home.join("suite")]});
    let meta = json!({"cwd": cwd, "bench_env": "clean", "bench_isolation": isolation});
    let projects = home.join(".claude/projects");
    let codex_env = BTreeMap::from([("CODEX_HOME".to_owned(), home.join(".codex").to_string_lossy().into_owned())]);
    let envelope = |provider: &str, env: &BTreeMap<String, String>| bench_isolation::envelope(provider, &meta, &home, &projects, env).unwrap().unwrap();

    let claude = envelope("claude", &BTreeMap::new());
    assert_eq!(claude.keep, [projects.join(hangar_workspace::worktrees::sanitize_cwd(&cwd.to_string_lossy()))]);
    assert!(claude.keep[0].is_dir(), "a pasta da conversa nasce antes do Claude");
    for hidden in [projects.clone(), home.join(".codex/sessions"), home.join(".gemini/antigravity-cli/conversations")] {
        assert!(claude.hide_history.contains(&hidden), "{hidden:?}: {:?}", claude.hide_history);
    }

    #[cfg(unix)]
    {
        let codex = envelope("codex", &codex_env);
        let own = home.join("b/harness/codex-home");
        assert_eq!(codex.env, [("CODEX_HOME".to_owned(), own.to_string_lossy().into_owned())]);
        assert_eq!(std::fs::read_link(own.join("auth.json")).unwrap(), home.join(".codex/auth.json"));
        assert!(codex.hide_history.contains(&home.join(".codex/sessions")) && codex.keep.is_empty());
    }
    // Sem atalho de arquivo, o `CODEX_HOME` próprio não monta e o Codex isolado não sobe.
    #[cfg(not(unix))]
    assert_eq!(bench_isolation::envelope("codex", &meta, &home, &projects, &codex_env).unwrap_err().code, "bench_isolation_io");

    let agy = envelope("antigravity", &BTreeMap::new());
    assert!(!agy.hide_history.iter().any(|path| path.starts_with(home.join(".gemini"))), "o Antigravity grava a conversa ali");
    assert!(agy.hide_history.contains(&projects));

    let plain = json!({"cwd": cwd, "bench_env": "clean"});
    assert!(bench_isolation::envelope("claude", &plain, &home, &projects, &BTreeMap::new()).unwrap().is_none());
    let program = vec!["claude".to_owned(), "-p".to_owned()];
    assert_eq!(bench_isolation::wrap("claude", &plain, &home, &projects, &BTreeMap::new(), program.clone()).unwrap(), program);
    assert!(!codex_launch::shared_pool("codex", &json!({"bench_env": "user", "bench_isolation": isolation}), true));
    assert!(codex_launch::shared_pool("codex", &json!({"bench_env": "user"}), true));
    let spec = record::claude_from_meta(&json!({"name": "b1", "key": "ef".repeat(16), "cwd": cwd, "session_id": SID,
        "bench_env": "clean", "bench_isolation": isolation}), "b1", 0.0).unwrap();
    assert_eq!(serde_json::to_value(spec.bench_isolation).unwrap(), isolation, "o envelope volta no spec que relança a sessão");
    let broken = json!({"name": "b1", "key": "ef".repeat(16), "cwd": cwd, "session_id": SID, "bench_env": "clean", "bench_isolation": {"copy": 1}});
    assert!(record::claude_from_meta(&broken, "b1", 0.0).is_err(), "envelope ilegível não vira sessão sem envelope");
    assert!(bench_isolation::envelope("claude", &broken, &home, &projects, &BTreeMap::new()).is_err());
}
