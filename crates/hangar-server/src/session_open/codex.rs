//! Plano de lançamento do Codex a partir do spec: o comando do lançador `hangar-server codex-tui` (o
//! mesmo na criação e no relançamento), o `-e` da sessão, o sidecar sem terminal e a pasta
//! pré-confiada no `config.toml` da conta. Port do ramo Codex de `registry.create`,
//! `_create_codex_headless`, `lancador.comando_do_lancador` e `sessions.pretrust_cwd`.
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::terminal::PaneSpec;
use super::{AgentProvider, OpenError, PermissionMode, ServiceTier, SessionSpec};

/// O nome do lançador antigo no PATH: panes abertos pela versão anterior ainda o rodam, e no Windows é
/// o `.cmd` do `install.ps1`, que passa a chamar o subcomando.
pub const LAUNCHER: &str = "hangar-codex-tui";
/// O lançador: subcomando do `hangar-server`.
pub const SUBCOMMAND: &str = "codex-tui";
/// O binário pelo PATH, quando a instalação não dá um caminho (servidor dos testes).
pub const SERVER: &str = "hangar-server";

/// O que o lançador recebe, venha do spec (criação) ou do sidecar (relançar a conversa aberta).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub cwd: String,
    pub codex_home: String,
    /// Id da conta (`default` na padrão).
    pub account: String,
    pub service_tier: Option<String>,
    pub resume: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Nome do modo do app; vira `--approval-policy`/`--sandbox`, nunca o padrão calado do lançador.
    pub mode: String,
    pub tool_output_token_limit: Option<u64>,
    pub prompt: Option<String>,
    pub imported_resume: bool,
    /// O comando do lançador antes dos argumentos (`launcher_program`); `None` = `hangar-server codex-tui` pelo PATH.
    pub launcher: Option<Vec<String>>,
}

/// O lançador da instalação que roda este servidor: o `hangar-server` do `current` quando é dele que
/// este binário roda (o caminho pelo link sobrevive à troca de versão), senão este binário. Um
/// `hangar-server` do PATH pode ser de outra versão e recusar os argumentos de agora. No Windows o
/// pane roda o `.cmd` do PATH, que o `install.ps1` aponta para o subcomando.
pub fn launcher_program(home: &Path, windows: bool) -> Option<Vec<String>> {
    if windows {
        return Some(vec![LAUNCHER.into()]);
    }
    let exe = std::env::current_exe().ok();
    launcher_from(home, exe.as_deref(), hangar_core::process::cargo_test_binary())
}

fn launcher_from(home: &Path, exe: Option<&Path>, test_binary: bool) -> Option<Vec<String>> {
    // O binário dos testes não é o servidor: atende o `hangar-server` do PATH, o falso que o teste pôs.
    if test_binary {
        return None;
    }
    let exe = exe?;
    let packaged = crate::install_root::current(home).join("bin").join(SERVER);
    let root = crate::install_root::current(home).canonicalize().ok();
    let program = match (root, exe.canonicalize().ok()) {
        (Some(root), Some(real)) if real.starts_with(&root) && packaged.is_file() => packaged,
        _ => exe.to_path_buf(),
    };
    Some(vec![program.to_string_lossy().into_owned(), SUBCOMMAND.into()])
}

/// Pasta absoluta da conta Codex pelo id (`resolve_account`), a mesma que a resolução conferiu.
pub fn home(server_env: &BTreeMap<String, String>, account_id: &str) -> Result<String, OpenError> {
    let service = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(server_env.clone()));
    let account = service.resolve(crate::accounts::Provider::Codex, account_id)
        .map_err(|error| OpenError::new(error.status, error.code, "conta Codex inválida").with_params(error.params))?;
    Ok(std::path::absolute(&account.home).unwrap_or(account.home).to_string_lossy().into_owned())
}

/// `PERMISSION_POLICIES`: modo do app → (aprovação, sandbox). Fora da lista não abre.
pub fn policy(mode: &str) -> Result<(&'static str, &'static str), OpenError> {
    crate::runtime::codex_launch::policy_of(mode).ok_or_else(|| OpenError::new(409, "erro_permissao_invalida",
        format!("modo de permissão desconhecido: {mode:?}; a sessão não foi aberta")))
}

/// `comando_do_lancador`, na ordem dele, com a política sempre explícita (matriz, item 17).
pub fn launcher_argv(launch: &Launch, windows: bool) -> Result<Vec<String>, OpenError> {
    let (approval, sandbox) = policy(&launch.mode)?;
    let mut argv: Vec<String> = launch.launcher.clone().unwrap_or_else(|| vec![SERVER.into(), SUBCOMMAND.into()]);
    argv.extend(["--cwd".into(), launch.cwd.clone()]);
    let mut flag = |name: &str, value: Option<&String>| if let Some(value) = value.filter(|v| !v.is_empty()) {
        argv.extend([name.to_owned(), value.clone()]);
    };
    flag("--service-tier", launch.service_tier.as_ref());
    flag("--codex-home", Some(&launch.codex_home));
    flag("--codex-account", Some(&launch.account));
    flag("--resume", launch.resume.as_ref());
    flag("--model", launch.model.as_ref());
    flag("--effort", launch.effort.as_ref());
    argv.extend(["--approval-policy".into(), approval.into(), "--sandbox".into(), sandbox.into()]);
    if let Some(limit) = launch.tool_output_token_limit {
        argv.extend(["--tool-output-token-limit".into(), limit.to_string()]);
    }
    if let Some(prompt) = launch.prompt.as_ref().filter(|p| !p.is_empty()) {
        argv.extend(prompt_args(prompt, windows));
    }
    Ok(argv)
}

/// Quebra de linha no argumento é cortada pelo `cmd` do `hangar-codex-tui.cmd` no Windows: a mensagem
/// com várias linhas vai em base64, alfabeto que nenhum shell corta nem toma por opção. No Windows vai
/// sempre assim: o psmux roda o comando pelo PowerShell, que corta o argumento na primeira aspa dupla.
pub fn prompt_args(prompt: &str, windows: bool) -> [String; 2] {
    if windows || prompt.contains(['\r', '\n']) {
        use base64::Engine;
        ["--prompt-b64".into(), base64::engine::general_purpose::STANDARD_NO_PAD.encode(prompt)]
    } else {
        ["--prompt".into(), prompt.to_owned()]
    }
}

/// O lançador da criação: a conta resolvida e a escolha do spec; o modo do spec vale.
pub fn creation(spec: &SessionSpec, codex_home: &str, prompt: Option<&str>) -> Launch {
    let account = match &spec.account { super::Account::Codex { account_id } => account_id.clone(), _ => "default".into() };
    Launch {
        cwd: spec.cwd.clone(), codex_home: codex_home.into(), account,
        service_tier: spec.service_tier.map(|t| t.name().to_owned()), resume: None,
        model: spec.model.clone(), effort: spec.effort.clone(),
        mode: spec.permission_mode.unwrap_or(PermissionMode::FullAccess).name().into(),
        tool_output_token_limit: None, prompt: prompt.map(str::to_owned), imported_resume: false, launcher: None,
    }
}

/// O pane do Codex: o lançador (no envelope do só leitura, se houver) e o `-e` da sessão.
pub fn pane(name: &str, key: &str, launch: &Launch, jev: bool, runtime_config: &Value, read_only: Option<&[String]>, windows: bool, server_env: &BTreeMap<String,String>)
    -> Result<PaneSpec, OpenError> {
    let mut command = launcher_argv(launch, windows)?;
    let context = crate::runtime::codex_launch::context_overrides(Path::new(&launch.codex_home), runtime_config);
    command.extend(context.into_iter().flat_map(|value| ["--config".to_owned(), value]));
    // Sem sincronização a TUI pula o preparo; o limite temporário continua sendo da abertura.
    if !launch.imported_resume && launch.account == "default" && server_env.get("CP_CODEX_SYNC_ENABLED")
        .is_some_and(|value| matches!(value.to_lowercase().as_str(), "0" | "false" | "no")) {
        let limit = crate::codex_setup::instructions::limit(Path::new(&launch.codex_home))
            .unwrap_or_else(|error| { tracing::warn!(%error, "limite das instruções do Codex não pôde ser lido"); json!(1048576) });
        command.extend(["--config".into(), format!("project_doc_max_bytes={limit}")]);
    }
    if let Some(prefix) = read_only {
        command = super::terminal::sandboxed(prefix, &command, windows);
    }
    let proxy = hangar_jev_aux_usage::ProxyAccess::from_env(|key| server_env.get(key).cloned());
    let mut env = super::claude::jev_pairs(jev, runtime_config, proxy.as_ref());
    env.push(("HANGAR_CLAUDE_SETTINGS".into(), String::new()));
    Ok(PaneSpec { name: name.into(), cwd: launch.cwd.clone(), provider: AgentProvider::Codex, key: key.into(), env, config_dir: None, command })
}

/// `_exigir_lancador_codex`: sem o lançador ou o `codex` no PATH o pane morre ao nascer e o
/// `new-session` devolve sucesso. Recusa antes de criar nada.
pub fn require_launcher(server_env: &BTreeMap<String, String>, launcher: Option<&[String]>) -> Result<(), OpenError> {
    let missing = |program: &str| crate::runtime::process::resolve_program(program, server_env).is_none();
    let program = launcher.and_then(<[String]>::first).map_or(SERVER, String::as_str);
    if missing(program) {
        return Err(OpenError::new(409, "erro_criacao_sessao", format!("{program} nao esta no PATH deste servidor — sem o lancador a \
            sessao Codex nasce e morre na hora, sem erro. Instale o Hangar: no Linux, scripts/install-claude-wrapper.sh; no Windows, install.ps1.")).because("launcher_missing"));
    }
    if missing("codex") {
        return Err(OpenError::new(409, "erro_criacao_sessao", "codex nao esta no PATH deste servidor — o lancador sobe o app-server com \
            ele, e sem isso a sessao Codex nasce e morre na hora, sem erro. Instale o CLI do Codex.").because("launcher_missing"));
    }
    Ok(())
}

/// O sidecar da sessão sem terminal, como o `sessions.save` do `_create_codex_headless` grava:
/// conta padrão sem `codex_account`, sem `service_tier` quando não escolhido.
pub fn headless_sidecar(spec: &SessionSpec, codex_home: &str) -> Map<String, Value> {
    let mut meta = json!({"name": spec.name, "provider": "codex", "thread_id": null, "rollout_path": "", "cwd": spec.cwd,
        "model": spec.model, "effort": spec.effort, "endpoint": null, "app_pid": null, "codex_home": codex_home, "key": spec.key,
        "permission_mode": spec.permission_mode.unwrap_or(PermissionMode::FullAccess).name(), "headless": true, "cano": null, "jev": spec.jev});
    if let super::Account::Codex { account_id } = &spec.account && account_id != "default" { meta["codex_account"] = json!(account_id); }
    if let Some(tier) = spec.service_tier { meta["service_tier"] = json!(ServiceTier::name(tier)); }
    if let Some(env) = spec.bench_env { meta["bench_env"] = json!(env); }
    super::open::worktree_origin(spec, &mut meta);
    meta.as_object().cloned().unwrap_or_default()
}

const PRETRUST_ATTEMPTS: usize = 5;

/// Onde a ponte de skills começa o bloco dela no `config.toml`: a confiança entra antes.
const MANAGED_BLOCK: &str = "# >>> hangar:";

/// `sessions.pretrust_cwd`: sem a pasta confiada a TUI nasce presa no "Do you trust…?", sem
/// thread e sem sidecar. Lê o TOML de verdade (tabela escrita de outro jeito também conta) e só
/// insere a que falta; nunca impede a abertura.
pub fn pretrust(codex_home: &Path, cwd: &str) {
    // `_pretrust_lock`: ler e regravar sem ela, duas aberturas juntas perdem a confiança de uma.
    static PRETRUST: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PRETRUST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let config = codex_home.join("config.toml");
    let result = (|| -> std::io::Result<()> {
        // O Codex e a integração também gravam este arquivo: texto que mudou desde a leitura é lido de novo.
        for _ in 0..PRETRUST_ATTEMPTS {
            let raw = match std::fs::read_to_string(&config) {
                Ok(raw) => raw,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error),
            };
            let parsed: toml::Table = toml::from_str(&raw).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
            if parsed.get("projects").and_then(|p| p.as_table()).is_some_and(|p| p.contains_key(cwd)) { return Ok(()); }
            let entry = format!("[projects.{}]\ntrust_level = \"trusted\"\n\n", serde_json::to_string(cwd).unwrap_or_default());
            let text = match raw.find(MANAGED_BLOCK) {
                Some(at) => format!("{}{entry}{}", &raw[..at], &raw[at..]),
                None => format!("{raw}\n{entry}"),
            };
            std::fs::create_dir_all(codex_home)?;
            match std::fs::read_to_string(&config) {
                Ok(current) if current != raw => continue,
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            return write_keeping_mode(&config, text.as_bytes());
        }
        Err(std::io::Error::other("o config.toml mudou durante a escrita"))
    })();
    if let Err(error) = result {
        tracing::warn!(config = %config.display(), %error, "pré-confiar a pasta no Codex falhou; a TUI pergunta na abertura");
    }
}

/// `_gravar_preservando`: troca atômica que mantém o modo do arquivo de antes.
fn write_keeping_mode(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mode = std::fs::metadata(path).ok().map(|m| m.permissions());
    crate::runtime::queue::atomic_write(path, bytes)?;
    if let Some(mode) = mode { std::fs::set_permissions(path, mode)?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Launch {
        Launch { cwd: "/w".into(), codex_home: "/h/.codex".into(), account: "default".into(), mode: "Full Access".into(), ..Launch::default() }
    }

    /// Aberturas ao mesmo tempo na mesma conta não perdem a confiança uma da outra.
    #[test]
    fn simultaneous_pretrusts_keep_every_folder() {
        let home = tempfile::tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(24));
        let threads: Vec<_> = (0..24).map(|i| {
            let (home, barrier) = (home.path().to_owned(), barrier.clone());
            std::thread::spawn(move || { barrier.wait(); pretrust(&home, &format!("/w/{i}")); })
        }).collect();
        for thread in threads { thread.join().unwrap(); }
        let parsed: toml::Table = toml::from_str(&std::fs::read_to_string(home.path().join("config.toml")).unwrap()).unwrap();
        assert_eq!(parsed["projects"].as_table().unwrap().len(), 24);
    }

    /// A ordem e os nomes do `comando_do_lancador`; a política vai sempre explícita.
    #[test]
    fn the_launcher_command_follows_the_python_order_with_an_explicit_policy() {
        assert_eq!(launcher_argv(&launch(), false).unwrap(), ["hangar-server", "codex-tui", "--cwd", "/w", "--codex-home", "/h/.codex", "--codex-account", "default",
            "--approval-policy", "never", "--sandbox", "danger-full-access"]);
        let full = Launch { service_tier: Some("priority".into()), resume: Some("t-1".into()), model: Some("gpt-5.5".into()), effort: Some("high".into()),
            mode: "Ask for approval".into(), tool_output_token_limit: Some(9000), prompt: Some("começa".into()), account: "b".into(), ..launch() };
        assert_eq!(launcher_argv(&full, false).unwrap(), ["hangar-server", "codex-tui", "--cwd", "/w", "--service-tier", "priority", "--codex-home", "/h/.codex",
            "--codex-account", "b", "--resume", "t-1", "--model", "gpt-5.5", "--effort", "high", "--approval-policy", "on-request",
            "--sandbox", "read-only", "--tool-output-token-limit", "9000", "--prompt", "começa"]);
        assert_eq!(policy("Approve for me").unwrap(), ("on-request", "workspace-write"));
    }

    /// A primeira mensagem com quebra de linha sai do comando do pane sem quebra; o lançador a lê inteira.
    #[test]
    fn a_multi_line_prompt_leaves_the_pane_command_without_a_line_break() {
        let text = "Primeira linha: responda apenas MULTI-OK.\r\nSegunda linha: confirme.\núltima";
        let argv = launcher_argv(&Launch { prompt: Some(text.into()), ..launch() }, false).unwrap();
        assert!(argv.iter().all(|arg| !arg.contains(['\r', '\n'])), "{argv:?}");
        let at = argv.iter().position(|arg| arg == "--prompt-b64").expect("--prompt-b64");
        assert!(!argv[at + 1].starts_with('-') && !argv[at + 1].contains(['=', ' ', '"', '\'']), "{}", argv[at + 1]);
        let raw: Vec<String> = argv[2..].to_vec();
        let Ok(crate::codex_tui::args::Parsed::Run(args)) = crate::codex_tui::args::parse(&raw, Some("cx")) else { panic!("{raw:?}") };
        assert_eq!(args.prompt.as_deref(), Some(text));
        assert_eq!(prompt_args("uma linha só", false), ["--prompt".to_owned(), "uma linha só".to_owned()]);
    }

    /// No Windows a primeira mensagem vai sempre em base64: o psmux roda o comando pelo PowerShell, que
    /// corta o argumento na primeira aspa dupla. No Linux a de uma linha segue crua.
    #[test]
    fn on_windows_the_prompt_never_reaches_the_pane_command_raw() {
        let line = r#"a folha "Mais ações" em C:\x\\y, do 'Expo' (`mobile/`)"#;
        let pane_of = |text: &str, windows: bool| pane("cx", "k", &Launch { prompt: Some(text.into()), ..launch() }, false, &Value::Null, None,
            windows, &BTreeMap::new()).unwrap().command;
        for text in [line.to_owned(), format!("{line}\nsegunda linha")] {
            let command = pane_of(&text, true);
            assert!(!command.iter().any(|arg| arg.contains("Mais") || arg == "--prompt"), "o prompt foi cru para o comando do pane: {command:?}");
            let at = command.iter().position(|arg| arg == "--prompt-b64").expect("--prompt-b64");
            let raw: Vec<String> = command[2..].to_vec();
            let Ok(crate::codex_tui::args::Parsed::Run(args)) = crate::codex_tui::args::parse(&raw, Some("cx")) else { panic!("{raw:?}") };
            assert_eq!(args.prompt.as_deref(), Some(text.as_str()), "{}", command[at + 1]);
        }
        assert!(pane_of(line, false).windows(2).any(|pair| pair[0] == "--prompt" && pair[1] == line));
    }

    /// O `hangar-server` do `current` quando este binário é dele; de um checkout, ele mesmo; nos
    /// testes, o do PATH; no Windows, o `.cmd` antigo que o instalador aponta para o subcomando.
    #[test]
    fn the_launcher_is_the_server_of_the_install_root_when_it_runs_from_there() {
        let home = tempfile::tempdir().unwrap();
        let current = home.path().join(".hangar").join("current");
        let exe = current.join("bin").join("hangar-server");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        let own = exe.to_string_lossy().into_owned();
        assert_eq!(launcher_from(home.path(), Some(&exe), false), Some(vec![own.clone(), "codex-tui".into()]));
        assert_eq!(launcher_from(home.path(), Some(&exe), true), None, "o binário de teste não é o servidor");
        // Servidor de um checkout com um `current` de outra versão: roda o próprio binário.
        let checkout = home.path().join("checkout").join("hangar-server");
        std::fs::create_dir_all(checkout.parent().unwrap()).unwrap();
        std::fs::write(&checkout, "").unwrap();
        assert_eq!(launcher_from(home.path(), Some(&checkout), false),
            Some(vec![checkout.to_string_lossy().into_owned(), "codex-tui".into()]));
        assert_eq!(launcher_from(home.path(), None, false), None);
        assert_eq!(launcher_program(home.path(), true), Some(vec!["hangar-codex-tui".to_owned()]));
        let argv = launcher_argv(&Launch { launcher: Some(vec![own.clone(), "codex-tui".into()]), ..launch() }, false).unwrap();
        assert_eq!(argv[..4], [own, "codex-tui".into(), "--cwd".into(), "/w".into()]);
    }

    /// Modo fora da lista nunca vira Full Access.
    #[test]
    fn an_unknown_mode_refuses_instead_of_full_access() {
        for mode in ["Read Only", "", "yolo"] {
            assert_eq!(launcher_argv(&Launch { mode: mode.into(), ..launch() }, false).unwrap_err().code, Some("erro_permissao_invalida"), "{mode:?}");
        }
    }

    #[test]
    fn the_pane_carries_jev_and_the_read_only_envelope() {
        let pane = pane("cx", "k", &launch(), false, &json!({}), Some(&["bwrap".into(), "--".into()]), false, &BTreeMap::new()).unwrap();
        assert_eq!(pane.command[..4], ["bwrap", "--", "/bin/sh", "-c"].map(str::to_owned));
        assert!(pane.command[4].starts_with("exec hangar-server codex-tui --cwd /w"), "{:?}", pane.command);
        assert_eq!(pane.env, [("HANGAR_JEV".to_owned(), "off".to_owned()), ("HANGAR_CLAUDE_SETTINGS".to_owned(), String::new())]);
        assert_eq!((pane.provider, pane.key.as_str(), pane.config_dir), (AgentProvider::Codex, "k", None));
    }

    /// Sem nada salvo a TUI sobe com 1M; o desligado gravado no Hangar não leva nada ao lançador.
    #[test]
    fn the_pane_asks_the_launcher_for_one_million_unless_turned_off() {
        let home = tempfile::tempdir().unwrap();
        let launch = Launch { codex_home: home.path().to_string_lossy().into_owned(), ..launch() };
        let command = pane("cx", "k", &launch, false, &json!({}), None, false, &BTreeMap::new()).unwrap().command;
        assert!(command.windows(2).any(|w| w == ["--config", "model_context_window=1000000"]), "{command:?}");
        assert!(command.windows(2).any(|w| w == ["--config", "model_auto_compact_token_limit=900000"]), "{command:?}");
        let off = pane("cx", "k", &launch, false, &json!({"codex_extended_context": false}), None, false, &BTreeMap::new()).unwrap().command;
        assert!(!off.iter().any(|a| a == "--config"), "{off:?}");
    }

    #[test]
    fn disabled_sync_keeps_the_instruction_limit_without_preparing_the_account() {
        let home = tempfile::tempdir().unwrap();
        let mut launch = Launch { codex_home: home.path().to_string_lossy().into_owned(), ..launch() };
        let config = json!({"codex_extended_context":false});
        for flag in ["0", "FALSE", "no"] {
            let env = BTreeMap::from([("CP_CODEX_SYNC_ENABLED".into(), flag.into())]);
            let command = pane("cx", "k", &launch, false, &config, None, false, &env).unwrap().command;
            assert!(command.windows(2).any(|pair|pair == ["--config", "project_doc_max_bytes=1048576"]));
            assert!(!home.path().join("config.toml").exists());
        }
        let env = BTreeMap::from([("CP_CODEX_SYNC_ENABLED".into(), "0".into())]);
        let path = home.path().join("config.toml");
        let original = b"project_doc_max_bytes = 2097152\n";
        std::fs::write(&path, original).unwrap();
        let command = pane("cx", "k", &launch, false, &config, None, false, &env).unwrap().command;
        assert!(command.iter().any(|arg|arg == "project_doc_max_bytes=2097152"));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        launch.imported_resume = true;
        let command = pane("cx", "k", &launch, false, &config, None, false, &env).unwrap().command;
        assert!(!command.iter().any(|arg|arg.starts_with("project_doc_max_bytes=")));
    }

    #[cfg(unix)]
    #[test]
    fn pretrust_inserts_before_the_managed_block_once_and_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config.toml");
        std::fs::write(&config, "model = \"m\"\n# >>> hangar: skills\n[x]\n").unwrap();
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o640)).unwrap();
        pretrust(home.path(), "/w/proj");
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(text, "model = \"m\"\n[projects.\"/w/proj\"]\ntrust_level = \"trusted\"\n\n# >>> hangar: skills\n[x]\n");
        assert_eq!(std::fs::metadata(&config).unwrap().permissions().mode() & 0o777, 0o640);
        pretrust(home.path(), "/w/proj");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text, "idempotente");
        // Tabela escrita de outro jeito também é a mesma pasta: nunca redefinir.
        std::fs::write(&config, "[projects]\n\"/w/b\" = { trust_level = \"trusted\" }\n").unwrap();
        pretrust(home.path(), "/w/b");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[projects]\n\"/w/b\" = { trust_level = \"trusted\" }\n");
        // Config quebrado não é sobrescrito e não derruba a abertura.
        std::fs::write(&config, "[[[").unwrap();
        pretrust(home.path(), "/w/c");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[[[");
        let fresh = tempfile::tempdir().unwrap();
        pretrust(&fresh.path().join(".codex"), "/w/d");
        assert_eq!(std::fs::read_to_string(fresh.path().join(".codex/config.toml")).unwrap(), "\n[projects.\"/w/d\"]\ntrust_level = \"trusted\"\n\n");
    }
}
