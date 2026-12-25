// O mesmo catálogo de cenários serve também os testes da abertura completa.
#[path = "../../hangar-server/src/session_open/cases.rs"]
#[allow(dead_code)]
mod cases;

use super::*;
use crate::test_support::{FakeMux, claude, failed, machine, ok, undo_not_inherited};

/// O argv do `new-session` escrito no cenário e o `-e` da sessão (depois de `CP_PROVIDER` e do
/// `WAYLAND_DISPLAY`, antes da conta).
fn expected_argv(name: &str) -> (Vec<String>, Vec<(String, String)>) {
    let fixture = cases::named(name);
    let tmux = fixture["result"]["subprocesses"].as_array().unwrap().iter().find(|p| p["prog"] == "tmux").unwrap();
    let concrete = |a: &str| a.replace("<ROOT>", "/r").replace("<REPO>", "/repo").replace("<uuid:1>", "11111111-1111-4111-8111-111111111111");
    let argv: Vec<String> = tmux["argv"].as_array().unwrap().iter().map(|a| concrete(a.as_str().unwrap())).collect();
    let env: Vec<(String, String)> = argv.windows(2).filter(|w| w[0] == "-e").filter_map(|w| w[1].split_once('='))
        .filter(|(k, _)| !["COLORTERM", "CLAUDE_CODE_TMUX_TRUECOLOR", "KIMI_CODE_TUI_FULL_SCREEN", "CP_SESSION_NAME",
            "CP_PROVIDER", "WAYLAND_DISPLAY", "CLAUDE_CONFIG_DIR"].contains(k))
        .map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    (argv, env)
}

/// O argv do cenário, mais o `CP_SESSION_KEY` (matriz, item 2) e o `/bin/sh -c` que tira o
/// `default-shell` do caminho: conta padrão com `env -u`, conta escolhida por `-e`.
#[test]
fn the_new_session_argv_is_the_expected_one_plus_the_session_key() {
    for (fixture, config_dir) in [("create_claude_terminal_default", None), ("create_claude_terminal_account_b", Some("/r/home/.claude-b"))] {
        let (mut python, env) = expected_argv(fixture);
        let at = python.iter().position(|a| a == "CP_PROVIDER=claude").unwrap() + 1;
        python.splice(at..at, ["-e".to_owned(), format!("CP_SESSION_KEY={}", "k".repeat(32))]);
        python.insert(0, "tmux".into());
        let last = python.len() - 1;
        python.splice(last..last, ["/bin/sh".to_owned(), "-c".to_owned()]);
        let mut ours = new_session_argv(&machine(), &claude(env, config_dir));
        let command = ours.pop().unwrap();
        ours.push(undo_not_inherited(&command));
        assert_eq!(ours, python, "{fixture}");
    }
}

/// O pane nasce com as variáveis de tela do servidor e as que faltam nele (o Computer Use recusa
/// sem `HYPRLAND_INSTANCE_SIGNATURE`).
#[test]
fn the_pane_is_born_with_every_display_variable_the_server_has_or_found() {
    let run = tempfile::tempdir().unwrap();
    std::fs::write(run.path().join("wayland-1"), "").unwrap();
    std::fs::create_dir_all(run.path().join("hypr").join("inst_1")).unwrap();
    let dir = run.path().to_string_lossy().into_owned();
    let current = |key: &str| match key { "DISPLAY" => Some(":0".to_owned()), "XDG_RUNTIME_DIR" => Some(dir.clone()), _ => None };
    let display = hangar_core::display_env::complete(current, "HYPRLAND_INSTANCE_SIGNATURE=inst_1\n", Some(run.path()));
    let pairs = [("WAYLAND_DISPLAY", "wayland-1"), ("DISPLAY", ":0"), ("HYPRLAND_INSTANCE_SIGNATURE", "inst_1"), ("XDG_RUNTIME_DIR", dir.as_str())];
    assert_eq!(display, pairs.map(|(k, v)| (k.to_owned(), v.to_owned())));
    let argv = new_session_argv(&TerminalEnv { display, ..machine() }, &claude(Vec::new(), None));
    for (key, value) in pairs {
        assert!(argv.windows(2).any(|w| w[0] == "-e" && w[1] == format!("{key}={value}")), "{key}: {argv:?}");
    }
}

/// Servidor com `CLAUDE_CONFIG_DIR` próprio exporta sempre, até a padrão; no psmux a padrão é a
/// ausência sem `env -u` (o pane herda de quem chama) e o comando vai sem `exec`, citado à moda dele.
#[test]
fn the_account_and_the_dialect_follow_the_multiplexer() {
    let mut env = machine();
    env.server_config_dir = Some("/r/home/.claude".into());
    let argv = new_session_argv(&env, &claude(Vec::new(), None));
    assert!(argv.contains(&"CLAUDE_CONFIG_DIR=/r/home/.claude".to_owned()));
    assert!(undo_not_inherited(argv.last().unwrap()).starts_with("exec claude "), "{argv:?}");
    let windows = TerminalEnv { windows: true, display: Vec::new(), default_config_dir: "C:\\Users\\j\\.claude".into(), ..machine() };
    let mut pane = claude(Vec::new(), Some("C:/Users/j/.claude/"));
    pane.command = vec!["claude".into(), "--settings".into(), "{\"a\":\"it's\"}".into()];
    let argv = new_session_argv(&windows, &pane);
    assert!(!argv.iter().any(|a| a.starts_with("CLAUDE_CONFIG_DIR=")), "a padrão escrita de outro jeito: {argv:?}");
    assert_eq!(argv.last().unwrap(), "claude --settings '{\"a\":\"it''s\"}'");
}

/// Nada que o servidor tmux herdou de outra sessão (subagente, Jev, ponte, portão de hooks,
/// motor, cano) nem segredo do servidor chega ao pane; o que a sessão põe por `-e` fica.
#[test]
fn the_pane_does_not_inherit_what_belongs_to_another_session() {
    let pane = claude(vec![("HANGAR_JEV".into(), "on".into()), ("TYPESAFE_API_KEY".into(), "k".into()),
        ("CLAUDE_CODE_SUBAGENT_MODEL".into(), "sonnet".into())], None);
    let command = new_session_argv(&machine(), &pane).pop().unwrap();
    let unset: Vec<&str> = command.split(" -u ").skip(1).map(|rest| rest.split(' ').next().unwrap()).collect();
    for var in ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_ENABLE_FUNCTION_HOOKS", "HANGAR_PLUGIN_URL", "HANGAR_PLUGIN_TOKEN",
        "JEV_ENDPOINT", "JEV_MODEL", "JEV_AUX_API_KEY", "JEV_TEXTO_CMD", "CP_ENGINE", "CP_ENGINE_SERVICE_TIER",
        "CLAUDE_CODE_DISABLE_AUTO_MEMORY", "HANGAR_MEMORY_BETA", "HANGAR_PREVIOUS_AUTO_MEMORY",
        "CLAUDE_CODE_MAX_CONTEXT_TOKENS", "HANGAR_CANO_KEY", "CP_PI_SESSION", "CP_AUTH_TOKEN", "HANGAR_INTERNAL_SECRET"] {
        assert!(unset.contains(&var), "{var} não sai: {command}");
    }
    for var in ["HANGAR_JEV", "TYPESAFE_API_KEY", "CLAUDE_CODE_SUBAGENT_MODEL", "CP_SESSION_KEY"] {
        assert!(!unset.contains(&var), "{var} é da sessão: {command}");
    }
    assert!(command.starts_with("exec env -u CLAUDE_CONFIG_DIR -u "), "{command}");
    // No psmux o pane herda de quem chama: o cliente sai sem eles.
    let client = client_command("tmux");
    let removed: Vec<String> = client.as_std().get_envs().filter(|(_, v)| v.is_none())
        .map(|(k, _)| k.to_string_lossy().into_owned()).collect();
    for var in ["CLAUDE_CODE_DISABLE_AUTO_MEMORY", "HANGAR_MEMORY_BETA", "HANGAR_PREVIOUS_AUTO_MEMORY",
        "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_SUBAGENT_MODEL", "HANGAR_PLUGIN_TOKEN", "TYPESAFE_API_KEY", "CP_AUTH_TOKEN"] {
        assert!(removed.iter().any(|r| r == var), "{var} fica no cliente: {removed:?}");
    }
    #[cfg(unix)]
    {
        let home = std::env::home_dir().filter(|path| path.is_dir());
        assert_eq!(client.as_std().get_current_dir(), home.as_deref(), "o servidor tmux nasceria na pasta do backend");
    }
}

/// O que o `hangar-engine` exporta é da sessão de motor que o pôs; o pane novo
/// não herda de um servidor tmux subido de dentro dela.
#[test]
fn the_pane_does_not_inherit_what_an_engine_exports() {
    let source = include_str!("../../hangar-accounts-service/src/engines/environment.rs");
    let exported: std::collections::BTreeSet<&str> = regex::Regex::new(r#""((?:ANTHROPIC|CLAUDE_CODE|CP_ENGINE|ENABLE|DISABLE)_[A-Z0-9_]+|CP_ENGINE)""#)
        .unwrap().captures_iter(source).map(|c| c.get(1).unwrap().as_str()).collect();
    assert!(exported.len() >= 20, "o padrão não achou as variáveis do motor: {exported:?}");
    let missing: Vec<&&str> = exported.iter().filter(|var| !NOT_INHERITED.contains(var)).collect();
    assert!(missing.is_empty(), "o pane herdaria do motor: {missing:?}");
}

#[tokio::test]
async fn the_scope_wraps_the_command_and_a_refused_scope_runs_once_without_it() {
    let scope: Vec<String> = ["systemd-run", "--user", "--scope", "--collect", "-q", "--"].map(str::to_owned).into();
    let mux = FakeMux { scope: scope.clone(), ..FakeMux::answering(vec![failed("Failed to start transient scope unit: Access denied\n")]) };
    spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap();
    let runs = mux.creations();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0][..6], scope[..]);
    assert_eq!(runs[1][0], "tmux", "a segunda vez sem o escopo");
    // O escopo perdido vai ao diário, como o `mux.scope_perdido` do Python.
    assert_eq!(*mux.notes.lock().unwrap(), [serde_json::json!({"evento": "mux.scope_perdido", "nivel": "aviso", "retorno": 1, "comando": "new-session"})]);
}

/// A recusa passageira do systemd a escopos criados juntos se repete, com espera, até três
/// vezes, sempre com o escopo; esgotada, é erro com o código dela.
#[tokio::test(start_paused = true)]
async fn the_transient_scope_refusal_is_retried_with_the_scope() {
    let scope: Vec<String> = ["systemd-run", "--user", "--scope", "--collect", "-q", "--"].map(str::to_owned).into();
    let missing = || failed("Failed to start transient scope unit: Unit run-p4242.scope not found.\n");
    let mux = FakeMux { scope: scope.clone(), ..FakeMux::answering(vec![missing(), missing()]) };
    spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap();
    assert_eq!(mux.creations().len(), 3);
    assert!(mux.creations().iter().all(|run| run[..6] == scope[..]), "todas com o escopo");
    let mux = FakeMux { scope: scope.clone(), ..FakeMux::answering(vec![missing(), missing(), missing(), missing()]) };
    let error = spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap_err();
    assert_eq!((error.code, mux.creations().len()), ("systemd_scope_unit_missing", 4));
    // O texto varia com o espaço livre da máquina.
    assert!(!error.stderr.is_empty());
}

/// Sem resposta no prazo (ou o psmux com código diferente de zero), a sessão pode ter nascido;
/// ela só vale se for esta (a chave dela), e uma de mesmo nome que não é esta é recusa.
#[tokio::test]
async fn an_unanswered_new_session_counts_only_when_the_session_is_this_one() {
    let key = format!("CP_SESSION_KEY={}\n", "k".repeat(32));
    let timeout = MuxOutput { code: None, stdout: String::new(), stderr: "o multiplexador não respondeu no prazo".into() };
    let answered = |stdout: &str| MuxOutput { code: Some(0), stdout: stdout.into(), stderr: String::new() };
    let mux = FakeMux::answering(vec![timeout.clone(), ok(), answered(&key)]);
    spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap();
    assert_eq!(mux.runs()[1], ["tmux", "has-session", "-t", "=s1"]);
    assert_eq!(mux.runs()[2], ["tmux", "show-environment", "-t", "=s1", "CP_SESSION_KEY"]);
    let other = FakeMux::answering(vec![failed("duplicate session: s1\n"), ok(), answered("CP_SESSION_KEY=outra\n")]);
    assert_eq!(spawn(&other, &machine(), &claude(Vec::new(), None)).await.unwrap_err().stderr, "duplicate session: s1");
    let gone = FakeMux::answering(vec![timeout, failed("can't find session: s1\n")]);
    assert_eq!(spawn(&gone, &machine(), &claude(Vec::new(), None)).await.unwrap_err().code, "terminal_nao_criado");
}

/// O `new-session` devolve 0 com o comando morto ao nascer (binário ausente, flag que o CLI
/// recusa); o pane é conferido até o fim da janela de nascimento e a morte é erro com código.
#[tokio::test(start_paused = true)]
async fn a_pane_that_dies_at_birth_is_an_error() {
    let mux = FakeMux::answering(vec![ok(), ok(), failed("can't find session: s1\n")]);
    let error = spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap_err();
    assert_eq!(error, SpawnError { code: "terminal_morreu_ao_nascer", stderr: "can't find session: s1".into() });
    let alive = FakeMux::answering(Vec::new());
    spawn(&alive, &machine(), &claude(Vec::new(), None)).await.unwrap();
    let polls = alive.runs().iter().filter(|run| run[1] == "has-session").count();
    assert_eq!(polls, 5, "conferido a cada 100 ms durante a janela");
}

/// A janela de nascimento é de relógio: um multiplexador lento não a estica pela soma das consultas.
#[tokio::test(start_paused = true)]
async fn the_birth_window_is_wall_clock_not_the_sum_of_sleeps() {
    let slow = FakeMux { delay: Duration::from_millis(300), ..FakeMux::default() };
    let start = tokio::time::Instant::now();
    spawn(&slow, &machine(), &claude(Vec::new(), None)).await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
}

/// Todo pane nasce com o provedor dele em `CP_PROVIDER` (o `/resume` do Python o deixava
/// vazio); o tipo não tem o vazio, e o `-e` vem antes de qualquer outro da sessão.
#[test]
fn every_pane_carries_its_provider() {
    for provider in AgentProvider::ALL {
        let argv = new_session_argv(&machine(), &PaneSpec { provider, ..claude(Vec::new(), None) });
        let at = argv.iter().position(|a| a == &format!("CP_PROVIDER={}", provider.name())).unwrap();
        assert_eq!((argv[at - 1].as_str(), argv[at - 2].as_str()), ("-e", "CP_SESSION_NAME=s1"));
    }
}

/// Sem resposta do multiplexador não é "não existe": a sessão pode estar de pé, e a falha volta
/// incerta (quem chama não desfaz a worktree debaixo dela).
#[tokio::test(start_paused = true)]
async fn a_silent_multiplexer_is_uncertain_not_absent() {
    let silent = || MuxOutput { code: None, stdout: String::new(), stderr: "o multiplexador não respondeu no prazo".into() };
    let mux = FakeMux::answering(vec![silent(), silent()]);
    assert_eq!(spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap_err().code, UNCERTAIN);
    let mux = FakeMux::answering(std::iter::once(ok()).chain(std::iter::repeat_n(silent(), 7)).collect());
    assert_eq!(spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap_err().code, UNCERTAIN, "a janela inteira sem resposta");
    let mux = FakeMux::answering(vec![ok(), ok(), silent(), ok()]);
    spawn(&mux, &machine(), &claude(Vec::new(), None)).await.expect("uma resposta perdida com o pane de pé no fim é nascimento");
}

#[tokio::test]
async fn a_refusal_is_an_error_with_the_stderr_tail() {
    let mux = FakeMux::answering(vec![failed("aviso\nduplicate session: s1\n\n")]);
    let error = spawn(&mux, &machine(), &claude(Vec::new(), None)).await.unwrap_err();
    assert_eq!(error, SpawnError { code: "terminal_nao_criado", stderr: "duplicate session: s1".into() });
}

#[test]
fn only_the_full_runtime_dir_text_is_fit_for_the_screen() {
    let error = |stderr: &str| SpawnError { code: "systemd_scope_unit_missing", stderr: stderr.into() };
    assert!(error(crate::scope::RUNTIME_DIR_FULL).runtime_dir_full().is_some_and(|text| text.contains("XDG_RUNTIME_DIR")));
    assert_eq!(error("Unit run-p1-i1.scope not found.").runtime_dir_full(), None);
}

#[cfg(target_os = "linux")]
#[test]
fn free_space_is_read_from_an_existing_dir_and_absent_for_a_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    assert!(crate::scope::free_mib(dir.path()).is_some_and(|mb| mb > 0), "{:?}", crate::scope::free_mib(dir.path()));
    assert_eq!(crate::scope::free_mib(&dir.path().join("ausente")), None);
}

/// No PowerShell a aspa curva fecha a string como a reta; no `sh` ela é texto.
#[test]
fn quote_keeps_every_single_quote_inside_the_argument() {
    assert_eq!(quote(r"C:\O'Neil\D’Ávila $x\a.exe", true), r"'C:\O''Neil\D’’Ávila $x\a.exe'");
    assert_eq!(quote("/home/D’Ávila", false), "'/home/D’Ávila'");
}
