//! O agy da ligação: o agente, as regras da sessão, o ambiente limpo e o tmux próprio.
use std::path::{Path, PathBuf};

use hangar_antigravity::call::{AGENT, CallTmux, McpCommand, Pane, agent_markdown, call_args, call_env, pane_command, settings};
use serde_json::Value;

fn mcp() -> McpCommand {
    McpCommand { program: PathBuf::from("/opt/hangar/bin/hangar-server"),
        args: vec!["mcp-stdio".into(), "--call".into(), "/h/.hangar/agent-call/mcp-call.json".into()] }
}

/// As linhas do frontmatter (entre os dois `---`) e o corpo.
fn split(markdown: &str) -> (Vec<&str>, &str) {
    let rest = markdown.strip_prefix("---\n").expect("frontmatter no começo");
    let end = rest.find("\n---\n").expect("fim do frontmatter");
    (rest[..end].lines().collect(), &rest[end + 5..])
}

#[test]
fn call_agent_has_no_default_tools_and_lists_the_mcp_server() {
    let markdown = agent_markdown(&mcp(), "Você é a voz do Assistente.", &["sessions", "assistant_propose_action"]);
    let (front, body) = split(&markdown);
    for line in ["mainAgent: true", "subagent: false", "tools: []", "excludeDefaultComponents: true", "inheritCustomizations: false"] {
        assert!(front.contains(&line), "falta {line:?} em {front:?}");
    }
    // Em mapa (`ligacao:` embaixo de `mcpServers:`) o agy descarta o servidor sem aviso: tem de ser lista.
    let at = front.iter().position(|line| *line == "mcpServers:").expect("mcpServers");
    let entry = &front[at + 1..];
    assert!(entry[0].starts_with("  - "), "mcpServers não é lista: {front:?}");
    let entry = entry.iter().take_while(|line| line.starts_with("    ") || line.starts_with("  - ")).copied().collect::<Vec<_>>().join("\n");
    assert!(entry.contains(r#"name: "ligacao""#), "{entry}");
    assert!(entry.contains(r#"command: "/opt/hangar/bin/hangar-server""#), "{entry}");
    assert!(entry.contains(r#"args: ["mcp-stdio","--call","/h/.hangar/agent-call/mcp-call.json"]"#), "{entry}");
    assert!(body.contains("Você é a voz do Assistente."), "{body}");
    // Sem a lista dos MCP no prompt, o modelo só chama o que o corpo nomeia.
    assert!(body.contains(r#"ServerName "ligacao""#) && body.contains("call_mcp_tool"), "{body}");
    assert!(body.contains("sessions") && body.contains("assistant_propose_action"), "{body}");
}

#[test]
fn call_agent_without_tools_says_so() {
    let markdown = agent_markdown(&mcp(), "Recado.", &[]);
    let (_, body) = split(&markdown);
    assert!(!body.contains("call_mcp_tool com"), "{body}");
    assert!(body.contains("nenhuma ferramenta"), "{body}");
}

#[test]
fn call_settings_deny_commands_files_and_urls_and_allow_only_the_call_mcp() {
    let rules: Value = serde_json::from_str(&settings()).unwrap();
    let list = |key: &str| -> Vec<String> {
        rules["permissions"][key].as_array().unwrap_or_else(|| panic!("{rules}")).iter().map(|v| v.as_str().unwrap().to_owned()).collect()
    };
    let deny = list("deny");
    for rule in ["command(*)", "read_file(*)", "write_file(*)", "url(*)"] {
        assert!(deny.iter().any(|r| r == rule), "falta {rule} em {deny:?}");
    }
    assert_eq!(list("allow"), ["mcp(ligacao/*)"]);
}

fn inherited(name: &str) -> Option<String> {
    Some(match name {
        "HOME" => "/h".into(),
        "PATH" => "/usr/bin:/bin".into(),
        other => format!("herdado-{other}"),
    })
}

#[test]
fn call_pane_starts_agy_with_a_clean_environment_and_the_fake_microphone() {
    let argv = pane_command(Path::new("/usr/bin/agy"), &inherited, "127.0.0.1:4100", "Ligação: atenda.");
    assert_eq!(&argv[..2], ["env", "-i"]);
    let at = argv.iter().position(|arg| arg == "/usr/bin/agy").expect("agy no comando");
    let env: Vec<&str> = argv[2..at].iter().map(String::as_str).collect();
    for pair in ["HOME=/h", "PATH=/usr/bin:/bin", "ANTIGRAVITY_MIC=127.0.0.1:4100", "BROWSER=true", "AGY_CLI_DISABLE_AUTO_UPDATE=1",
        "AGY_ACP_FORCE_FILE_STORAGE=1"] {
        assert!(env.contains(&pair), "falta {pair} em {env:?}");
    }
    assert!(env.contains(&&*format!("SSH_CONNECTION={}", hangar_antigravity::env::SEPARATE_LOGIN)), "{env:?}");
    for gone in ["CP_AUTH_TOKEN", "CP_SESSION_KEY", "TMUX", "GEMINI_API_KEY", "DISPLAY"] {
        assert!(!env.iter().any(|pair| pair.starts_with(&format!("{gone}="))), "{gone} herdado: {env:?}");
    }
    assert_eq!(&argv[at + 1..at + 4], ["--agent", AGENT, "--no-server"]);
    assert_eq!(argv[at + 4..], ["--settings".to_owned(), settings(), "--prompt-interactive".to_owned(), "Ligação: atenda.".to_owned()]);
}

/// A abertura da Voz ao vivo é longa e tem aspas e quebras de linha: chega inteira pelo arquivo, como um argumento só.
#[cfg(unix)]
#[test]
fn the_opening_from_a_file_reaches_the_agy_as_one_argument() {
    let tmp = tempfile::tempdir().unwrap();
    let agy = tmp.path().join("agy");
    hangar_core::terminal_process::write_test_executable(&agy, "#!/bin/sh\nprintf '%s\\0' \"$@\"\n");
    let opening = tmp.path().join("abertura.txt");
    let text = "Você é \"a voz\".\n- fale $HOME e `date`; 'assim'";
    std::fs::write(&opening, text).unwrap();
    let path = |name: &str| (name == "PATH").then(|| "/usr/bin:/bin".to_owned());
    let argv = hangar_antigravity::call::pane_command_from_file(&agy, &path, "127.0.0.1:4100", "gemini-x", &opening);
    let out = std::process::Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let seen = String::from_utf8(out.stdout).unwrap();
    let args: Vec<&str> = seen.trim_end_matches('\0').split('\0').collect();
    let mut expected = call_args(Some("gemini-x"), &settings());
    expected.extend(["--prompt-interactive".to_owned(), text.to_owned()]);
    assert_eq!(args, expected);
    assert!(expected.windows(2).any(|pair| pair == ["--model", "gemini-x"]));
}

#[test]
fn the_windows_environment_keeps_the_home_and_sockets_and_nothing_secret() {
    let env = call_env(true, &inherited, "127.0.0.1:4100");
    let has = |name: &str| env.iter().any(|(key, _)| key == name);
    for kept in ["USERPROFILE", "LOCALAPPDATA", "SYSTEMROOT", "PATH", "SSH_CONNECTION", "ANTIGRAVITY_MIC"] { assert!(has(kept), "falta {kept}"); }
    for gone in ["CP_AUTH_TOKEN", "GEMINI_API_KEY", "SHELL"] { assert!(!has(gone), "{gone} herdado"); }
}

/// O tmux da ligação de verdade, com um `agy` falso que conta ao teste o ambiente e os argumentos que recebeu.
#[cfg(unix)]
#[test]
fn call_tmux_runs_the_pane_in_its_own_server_and_stop_closes_it() {
    use std::io::Read as _;
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fake = tmp.path().join("agy");
    hangar_core::terminal_process::write_test_executable(&fake, format!("#!/bin/bash\n{{ pwd; printf '%s\\n' \"$@\"; echo ---; env; }} > /dev/tcp/127.0.0.1/{port}\nexec cat\n"));
    let dir = tmp.path().join("ligacao");
    std::fs::create_dir(&dir).unwrap();

    let tmux = CallTmux { socket: format!("hangar-call-test-{}", std::process::id()),
        env: vec![("TMUX_TMPDIR".into(), tmp.path().to_string_lossy().into_owned())], ..CallTmux::default() };
    struct Down(CallTmux);
    impl Drop for Down { fn drop(&mut self) { let _ = self.0.stop(None); } }
    let down = Down(tmux.clone());

    let (seen, report) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        let _ = seen.send(text);
    });
    let inherited = |name: &str| (name == "PATH").then(|| "/usr/bin:/bin".to_owned()).or_else(|| Some(format!("herdado-{name}")));
    let pane = tmux.start(&dir, &pane_command(&fake, &inherited, "127.0.0.1:4100", "Ligação: atenda.")).unwrap();
    let text = report.recv_timeout(Duration::from_secs(20)).expect("o agy falso não rodou no pane");
    reader.join().unwrap();
    let (head, env) = text.split_once("---\n").unwrap();
    let head: Vec<&str> = head.lines().collect();
    assert_eq!(Path::new(head[0]).canonicalize().unwrap(), dir.canonicalize().unwrap(), "o pane roda na pasta da ligação");
    assert_eq!(&head[1..4], ["--agent", AGENT, "--no-server"]);
    assert!(env.lines().any(|line| line == "ANTIGRAVITY_MIC=127.0.0.1:4100"), "{env}");
    assert!(!env.lines().any(|line| line.starts_with("TMUX=") || line.starts_with("TMUX_PANE=")), "o tmux vazou ao agy: {env}");
    assert!(tmux.alive());

    tmux.stop(pane.as_ref()).unwrap();
    assert!(!tmux.alive(), "o stop deixou o tmux da ligação vivo");
    // Parar o que já parou não é erro: o fim da ligação pode chegar depois de o agy cair.
    tmux.stop(pane.as_ref()).unwrap();
    drop(down);
}

/// O processo saiu ou é zumbi esperando quem o recolha.
#[cfg(target_os = "linux")]
fn gone(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map_or(true, |stat| stat.rsplit_once(')').is_some_and(|(_, rest)| matches!(rest.split_whitespace().next(), Some("Z" | "X"))))
}

/// O `kill-server` só manda SIGHUP: um agy que o ignora (e ao SIGTERM) sobrevivia ao fim da ligação.
#[cfg(target_os = "linux")]
#[test]
fn call_stop_ends_an_agy_that_ignores_the_hangup() {
    use std::io::Read as _;
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fake = tmp.path().join("agy");
    // Sem ler o terminal: o fim do pane não o derruba, só o sinal.
    hangar_core::terminal_process::write_test_executable(&fake, format!("#!/bin/bash\ntrap '' HUP TERM\necho $$ > /dev/tcp/127.0.0.1/{port}\nexec tail -f /dev/null\n"));
    let dir = tmp.path().join("ligacao");
    std::fs::create_dir(&dir).unwrap();

    // Sem espera depois do SIGTERM, que o agy falso ignora: o SIGKILL vem logo.
    let tmux = CallTmux { socket: format!("hangar-call-hup-{}", std::process::id()),
        env: vec![("TMUX_TMPDIR".into(), tmp.path().to_string_lossy().into_owned())], grace: Duration::ZERO, ..CallTmux::default() };
    struct Down(CallTmux, Option<hangar_antigravity::call::Pane>);
    impl Drop for Down { fn drop(&mut self) { let _ = self.0.stop(self.1.as_ref()); } }
    let mut down = Down(tmux.clone(), None);

    let (seen, report) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        let _ = seen.send(text);
    });
    // Mais de um argumento: o tmux roda o comando sem shell no meio, e o pid do pane é o do agy.
    let pane = tmux.start(&dir, &["env".to_owned(), fake.to_string_lossy().into_owned()]).unwrap().expect("o tmux não deu o pid do pane");
    down.1 = Some(pane);
    let pid: u32 = report.recv_timeout(Duration::from_secs(20)).expect("o agy falso não rodou no pane").trim().parse().unwrap();
    reader.join().unwrap();
    assert_eq!(pid, pane.pid, "o pid guardado não é o do agy");
    assert_eq!(Pane::from_line(&pane.to_line().unwrap()), Some(pane), "o servidor seguinte acha o mesmo processo");
    assert!(!gone(pid));

    tmux.stop(Some(&pane)).unwrap();
    assert!(gone(pid), "o agy que ignora o SIGHUP sobreviveu ao stop");
    drop(down);
}
