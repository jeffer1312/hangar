//! Adaptador de processos do multiplexador para o lançador de terminais.
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::future::BoxFuture;

pub use hangar_terminal_launch::{
    Mux, MuxOutput, NOT_INHERITED, PaneSpec, Presence, SpawnError, TerminalEnv, UNCERTAIN,
    client_command, config_dir_to_export, exports_config_dir, join, new_session_argv, presence, sandboxed, spawn,
};
pub(crate) use hangar_terminal_launch::{SERVER_SECRETS, target};

/// O argv que vai ao processo de verdade. O systemd grava a linha de comando do escopo no journal:
/// o escopo leva descrição própria, e o `-e` de chave secreta vira um arquivo que o shell do pane lê
/// e apaga antes do agente (fora também do `/proc/<pid>/cmdline`). Devolve o conteúdo do arquivo.
#[cfg_attr(not(unix), allow(dead_code))]
fn private_launch(mut argv: Vec<String>, file: &Path) -> (Vec<String>, Option<String>) {
    let Some(at) = argv.iter().position(|a| a == "new-session") else { return (argv, None) };
    let name = argv[at..].windows(2).find(|w| w[0] == "-s").map(|w| w[1].clone()).unwrap_or_default();
    let scoped = argv.first().is_some_and(|p| Path::new(p).file_name().is_some_and(|f| f == "systemd-run"));
    let mut at = at;
    if scoped && let Some(end) = argv[..at].iter().position(|a| a == "--") {
        argv.insert(end, format!("--description=hangar:{name}"));
        at += 1;
    }
    let secret = |pair: &str| pair.split_once('=').is_some_and(|(k, _)| ["_API_KEY", "_TOKEN", "_SECRET"].iter().any(|s| k.ends_with(s)));
    let shell = argv.len() >= 3 && argv[argv.len() - 3] == "/bin/sh" && argv[argv.len() - 2] == "-c";
    if !shell { return (argv, None) }
    let mut contents = String::new();
    let mut i = at;
    while i + 1 < argv.len() {
        if argv[i] == "-e" && secret(&argv[i + 1]) {
            let (key, value) = argv[i + 1].split_once('=').unwrap();
            contents.push_str(&format!("export {key}={}\n", quote(value)));
            argv.drain(i..i + 2);
        } else { i += 1; }
    }
    if contents.is_empty() { return (argv, None) }
    let path = quote(&file.to_string_lossy());
    let command = argv.pop().unwrap();
    argv.push(format!(". {path} && rm -f {path} && {command}"));
    (argv, Some(contents))
}

fn quote(value: &str) -> String { format!("'{}'", value.replace('\'', "'\\''")) }

/// Grava o arquivo de segredos do pane: só o dono lê, nome novo por subida.
#[cfg(unix)]
fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        // O pane lê e apaga em instantes; o que passou de 10 min é de uma subida que não respondeu.
        let stale = std::time::SystemTime::now() - Duration::from_secs(600);
        for entry in std::fs::read_dir(dir)?.flatten() {
            if entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at < stale) {
                if let Err(error) = std::fs::remove_file(entry.path()) {
                    tracing::warn!(kind = ?error.kind(), "arquivo de segredos antigo do pane não foi apagado");
                }
            }
        }
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(contents.as_bytes())
}

/// O processo de verdade, sem os segredos do servidor no ambiente do cliente (que vira o do
/// servidor tmux quando é ele quem o sobe).
/// `probe`: a sondagem do escopo (a do systemd; os testes trocam por uma falsa).
/// `diary`: a pasta do diário (sem ela, nada é gravado: os testes não escrevem no da máquina).
pub struct ProcessMux { pub timeout: Duration, pub probe: fn() -> Vec<String>, pub diary: Option<PathBuf> }

impl Default for ProcessMux { fn default() -> Self { Self { timeout: Duration::from_secs(5), probe: systemd_scope, diary: None } } }

/// Bloqueante: a primeira chamada roda o `systemd-run` da sondagem.
pub(crate) fn systemd_scope() -> Vec<String> {
    #[cfg(unix)]
    { crate::runtime::process::scope_prefix().iter().map(|a| a.to_string_lossy().into_owned()).collect() }
    #[cfg(not(unix))]
    { Vec::new() }
}

impl Mux for ProcessMux {
    fn scope(&self) -> BoxFuture<'_, Vec<String>> {
        let probe = self.probe;
        Box::pin(async move {
            tokio::task::spawn_blocking(probe).await.unwrap_or_else(|error| {
                tracing::warn!(%error, "sondagem do escopo systemd falhou; o terminal sobe sem o escopo");
                Vec::new()
            })
        })
    }

    fn diary(&self, line: serde_json::Value) {
        if self.diary.is_some() { hangar_core::diag::record(self.diary.clone(), vec![line], "multiplexador"); }
    }

    fn run(&self, argv: Vec<String>) -> BoxFuture<'_, MuxOutput> {
        Box::pin(async move {
            #[cfg(unix)]
            let (argv, secrets) = match std::env::var_os("XDG_RUNTIME_DIR") {
                Some(dir) => {
                    let path = Path::new(&dir).join("hangar/env").join(format!("{}.env", hangar_core::ids::random_hex(8)));
                    match private_launch(argv.clone(), &path) {
                        (private, Some(contents)) => match write_private(&path, &contents) {
                            Ok(()) => (private, Some(path)),
                            Err(error) => {
                                tracing::warn!(kind = ?error.kind(), "arquivo de segredos do pane não foi gravado; as chaves seguem pelo -e");
                                if self.diary.is_some() {
                                    let line = serde_json::json!({"evento": "mux.segredos_no_argv", "nivel": "aviso", "erro_tipo": format!("{:?}", error.kind())});
                                    let _ = hangar_core::diag::record(self.diary.clone(), vec![line], "multiplexador").await;
                                }
                                (argv, None)
                            }
                        },
                        (private, None) => (private, None),
                    }
                }
                None => (argv, None),
            };
            let Some((program, args)) = argv.split_first() else { return MuxOutput::default() };
            let simultaneous = RUNNING.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let started = std::time::Instant::now();
            let mut command = client_command(program);
            command.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
            #[cfg(windows)]
            if creation_flags(args) != 0 { command.creation_flags(creation_flags(args)); }
            // O pane do psmux herda o PATH deste cliente, copiado na subida do servidor.
            #[cfg(windows)]
            if args.first().is_some_and(|arg| arg == "new-session") && let Some(path) = std::env::var_os("PATH") {
                command.env("PATH", hangar_core::process::with_installed_path(&path));
            }
            let (out, failure) = match tokio::time::timeout(self.timeout, command.output()).await {
                Ok(Ok(out)) => (MuxOutput { code: out.status.code(), stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned() }, None),
                Ok(Err(error)) => (MuxOutput { code: None, stdout: String::new(), stderr: error.to_string() }, Some(("OSError", error.raw_os_error()))),
                Err(_) => (MuxOutput { code: None, stdout: String::new(), stderr: "o multiplexador não respondeu no prazo".into() }, Some(("TimeoutExpired", None))),
            };
            RUNNING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            // Recusado, o pane não nasceu e ninguém vai ler o arquivo; sem resposta, ele pode ter nascido.
            #[cfg(unix)]
            if let Some(path) = &secrets && out.code.is_some_and(|code| code != 0) { let _ = std::fs::remove_file(path); }
            if self.diary.is_some()
                && let Some(line) = command_line(&argv, &out, failure, started.elapsed(), self.timeout, simultaneous) {
                let _ = hangar_core::diag::record(self.diary.clone(), vec![line], "multiplexador").await;
            }
            out
        })
    }
}

/// O `new-session` sai do Job do servidor (`CREATE_BREAKAWAY_FROM_JOB`): o psmux sobe dele o servidor
/// da sessão, e dentro do Job a sessão morreria quando o backend reinicia.
#[cfg_attr(not(windows), allow(dead_code))]
fn creation_flags(args: &[String]) -> u32 {
    if args.first().is_some_and(|cmd| cmd == "new-session") { 0x0100_0000 } else { 0 }
}

static RUNNING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Os subcomandos que o diário nomeia; o resto vira "outro" (nunca o argv, que pode levar texto da sessão).
const DIARY_COMMANDS: [&str; 19] = ["list-sessions", "list-panes", "has-session", "show-options", "display-message", "display",
    "new-session", "new-window", "set-option", "kill-session", "rename-session", "send-keys", "capture-pane", "set-buffer",
    "show-buffer", "delete-buffer", "load-buffer", "paste-buffer", "resize-window"];
/// Consultas cujo "não existe" (rc 1) é resposta, não falha.
const ABSENCE_OK: [&str; 4] = ["list-sessions", "list-panes", "has-session", "show-options"];

/// Comandos cujo argv leva texto da sessão: o stderr deles pode repetir esse texto.
const TEXT_COMMANDS: [&str; 4] = ["send-keys", "set-buffer", "load-buffer", "paste-buffer"];

/// A linha `mux.comando` do `tmux._run` do Python: comando falho (fora a ausência esperada), sem
/// resposta ou de 1 s ou mais. Sem argv; do stderr, a primeira linha (o que separa ausência que o
/// filtro não conhece de falha real), fora dos comandos que levam texto.
fn command_line(argv: &[String], out: &MuxOutput, failure: Option<(&str, Option<i32>)>, elapsed: Duration, limit: Duration,
                simultaneous: usize) -> Option<serde_json::Value> {
    let mux = Path::new(&argv[0]).file_stem().is_some_and(|s| s == "tmux" || s == "psmux");
    let command = if argv[0] == "systemd-run" { "systemd-scope" }
        else { argv.get(1).filter(|c| mux && DIARY_COMMANDS.contains(&c.as_str())).map_or("outro", String::as_str) };
    let failed = out.code.is_some_and(|code| code != 0);
    let stderr = out.stderr.as_str();
    let absent = ["no server", "no sessions", "can't find session", "no such session", "invalid option: @cp_hidden", "invalid option: @cp_login_owner"].iter().any(|p| stderr.starts_with(p))
        || (stderr.starts_with("error connecting to ") && stderr.trim_end().ends_with("(No such file or directory)"));
    let expected = failure.is_none() && out.code == Some(1) && ABSENCE_OK.contains(&command) && absent;
    let ms = elapsed.as_millis() as u64;
    if failure.is_none() && !(failed && !expected) && ms < 1000 { return None; }
    let mut line = serde_json::json!({"evento": "mux.comando", "nivel": if failed && !expected { "erro" } else { "aviso" }, "comando": command,
        "ms": ms, "limite_ms": limit.as_millis() as u64, "simultaneos": simultaneous, "retorno": out.code,
        "erro_tipo": failure.map_or(if failed { "retorno" } else { "" }, |(kind, _)| kind), "errno": failure.and_then(|(_, errno)| errno)});
    if failed && !TEXT_COMMANDS.contains(&command) && let Some(first) = stderr.lines().map(str::trim).find(|l| !l.is_empty()) {
        line["stderr"] = first.chars().take(160).collect::<String>().into();
    }
    #[cfg(target_os = "linux")]
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let kb = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim().split_whitespace().next()?.parse::<u64>().ok());
        if let (Some(total), Some(free)) = (kb("MemTotal:"), kb("MemAvailable:")) {
            line["memoria_total_mb"] = (total / 1024).into();
            line["memoria_disponivel_mb"] = (free / 1024).into();
        }
    }
    Some(line)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use hangar_session_open_policy::AgentProvider;
    use hangar_terminal_launch::test_support::{claude, machine};
    #[cfg(target_os = "linux")]
    use hangar_terminal_launch::test_support::{FakeMux, ok};
    pub(crate) use hangar_terminal_launch::test_support::{machine_at, undo_not_inherited};
    use serde_json::Value;

    /// No dash (Ubuntu, Debian) o `sh -c` fica de pai do comando: sem `exec` a restauração via o shell, não o
    /// agente. O envelope falso entrega o `sh -c` a um dash falso, que só sai do caminho com `exec`.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_read_only_agent_replaces_the_shell_inside_the_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let (dash, bwrap) = (dir.path().join("dash"), dir.path().join("bwrap"));
        hangar_core::terminal_process::write_test_executable(&dash, "#!/bin/bash\nshift\neval \"$1\"\n");
        hangar_core::terminal_process::write_test_executable(&bwrap, format!("#!/bin/bash\nshift\nexec '{}' \"$@\"\n", dash.display()));
        let argv = sandboxed(&[bwrap.to_string_lossy().into_owned()], &["sleep".into(), "30".into()], false);
        let mut child = std::process::Command::new(&argv[0]).args(&argv[1..]).spawn().unwrap();
        let comm = || std::fs::read_to_string(format!("/proc/{}/comm", child.id())).unwrap_or_default().trim().to_owned();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while comm() != "sleep" && std::time::Instant::now() < end { std::thread::sleep(Duration::from_millis(20)); }
        let seen = comm();
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(seen, "sleep", "o processo da sessão é o agente, não o shell");
    }



    /// O comando do agente não passa pelo shell do usuário: o `config.fish` que trava (keyring preso)
    /// seguraria a sessão sem prazo.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_agent_command_does_not_go_through_the_user_default_shell() {
        let dir = tempfile::tempdir().unwrap();
        let (marker, ran) = (dir.path().join("shell-do-usuario"), dir.path().join("rodou"));
        let shell = dir.path().join("fakeshell");
        hangar_core::terminal_process::write_test_executable(&shell, format!("#!/bin/sh\ntouch '{}'\nexec /bin/sh \"$@\"\n", marker.display()));
        let conf = dir.path().join("tmux.conf");
        std::fs::write(&conf, format!("set -g default-shell '{}'\n", shell.display())).unwrap();
        let program = dir.path().join("tmux");
        let socket = format!("hangar-shell-{}", std::process::id());
        hangar_core::terminal_process::write_test_executable(&program, format!("#!/bin/sh\nexec tmux -L {socket} -f '{}' \"$@\"\n", conf.display()));
        let env = TerminalEnv { program: program.to_string_lossy().into_owned(), ..machine() };
        let mut pane = claude(Vec::new(), None);
        pane.cwd = dir.path().to_string_lossy().into_owned();
        pane.command = vec!["touch".into(), ran.to_string_lossy().into_owned()];
        let argv = new_session_argv(&env, &pane);
        let status = std::process::Command::new(&argv[0]).args(&argv[1..]).status().unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(15);
        while !ran.exists() && std::time::Instant::now() < end { std::thread::sleep(Duration::from_millis(50)); }
        let _ = std::process::Command::new(&program).arg("kill-server").status();
        assert!(status.success() && ran.exists(), "o comando rodou: {argv:?}");
        assert!(!marker.exists(), "o default-shell do usuário não entra: {argv:?}");
    }



    /// A chave secreta sai do argv (o systemd grava a linha de comando do escopo no journal) e vai a um
    /// arquivo que o shell do pane lê e apaga antes do agente; o escopo ganha descrição própria.
    #[cfg(unix)]
    #[test]
    fn secrets_leave_the_command_line_for_a_file_the_pane_reads_and_deletes() {
        let pane = claude(vec![("TYPESAFE_API_KEY".into(), "sk-a'b".into()), ("HANGAR_PLUGIN_TOKEN".into(), "k.t".into()),
            ("HANGAR_JEV".into(), "on".into())], None);
        let mut argv: Vec<String> = ["/usr/bin/systemd-run", "--user", "--scope", "--collect", "-q", "--"].map(str::to_owned).into();
        argv.extend(new_session_argv(&machine(), &pane));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("s1.env");
        let (private, contents) = private_launch(argv, &file);
        let joined = private.join(" ");
        assert!(!joined.contains("sk-a") && !joined.contains("k.t"), "{joined}");
        assert!(private.windows(2).any(|w| w[0] == "-e" && w[1] == "HANGAR_JEV=on"), "{joined}");
        assert!(private.windows(2).any(|w| w[0] == "-e" && w[1] == format!("CP_SESSION_KEY={}", "k".repeat(32))), "{joined}");
        assert_eq!(private[..6].join(" "), "/usr/bin/systemd-run --user --scope --collect -q --description=hangar:s1");
        std::fs::write(&file, contents.unwrap()).unwrap();
        // O printenv do macOS aceita uma variável por chamada.
        let shell = private.last().unwrap().rsplit_once(" exec env ").map(|(head, _)| format!("{head} printenv TYPESAFE_API_KEY && printenv HANGAR_PLUGIN_TOKEN")).unwrap();
        let out = std::process::Command::new("/bin/sh").args(["-c", &shell]).env_clear().output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "sk-a'b\nk.t\n", "{shell}");
        assert!(!file.exists());
    }

    /// Prova na máquina: tmux isolado (`-L`) e escopo de verdade do systemd. O agente recebe a chave,
    /// o arquivo some e o journal só tem a descrição. `cargo test … -- --ignored real_scope`.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "usa o systemd e o journal do usuário"]
    async fn real_scope_keeps_the_key_out_of_the_journal() {
        let dir = tempfile::tempdir().unwrap();
        let socket = format!("kr-{}", hangar_core::ids::random_hex(4));
        let tmux = dir.path().join("tmux");
        std::fs::write(&tmux, format!("#!/bin/sh\nexec tmux -L {socket} -f /dev/null \"$@\"\n")).unwrap();
        std::fs::set_permissions(&tmux, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let key = format!("sk-{}", hangar_core::ids::random_hex(8));
        let out = dir.path().join("out");
        let env = TerminalEnv { program: tmux.to_string_lossy().into_owned(), display: Vec::new(), ..machine() };
        let pane = PaneSpec { name: socket.clone(), cwd: dir.path().to_string_lossy().into_owned(), provider: AgentProvider::Claude,
            key: "k".repeat(32), env: vec![("TYPESAFE_API_KEY".into(), key.clone())], config_dir: None,
            command: vec!["sh".into(), "-c".into(), format!("printenv TYPESAFE_API_KEY > {}; sleep 30", out.display())] };
        let mux = ProcessMux::default();
        let spawned = spawn(&mux, &env, &pane).await;
        let seen = (0..50).find_map(|_| { std::thread::sleep(Duration::from_millis(100)); std::fs::read_to_string(&out).ok().filter(|s| !s.is_empty()) });
        let _ = std::process::Command::new(&tmux).arg("kill-server").status();
        spawned.unwrap();
        assert_eq!(seen.as_deref(), Some(format!("{key}\n").as_str()));
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap();
        let left: Vec<_> = std::fs::read_dir(Path::new(&runtime).join("hangar/env")).unwrap().flatten()
            .filter(|e| std::fs::read_to_string(e.path()).is_ok_and(|s| s.contains(&key))).collect();
        assert!(left.is_empty(), "arquivo ficou: {left:?}");
        std::thread::sleep(Duration::from_secs(1));
        let journal = std::process::Command::new("journalctl").args(["--user", "--since", "-2min", "--no-pager"]).output().unwrap();
        let journal = String::from_utf8_lossy(&journal.stdout);
        assert!(journal.contains(&format!("Started hangar:{socket}")), "sem a descrição no journal");
        assert!(!journal.contains(&key), "a chave foi ao journal");
    }

    /// Subida que não respondeu deixa o arquivo para trás; a próxima gravação o apaga.
    #[cfg(unix)]
    #[test]
    fn an_old_secrets_file_is_swept_by_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old.env");
        std::fs::write(&old, "export K='v'\n").unwrap();
        std::fs::File::options().write(true).open(&old).unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
        let fresh = dir.path().join("fresh.env");
        write_private(&fresh, "export K='w'\n").unwrap();
        assert!(!old.exists());
        assert!(fresh.exists());
    }

    /// Sem segredo, sem arquivo; sem escopo, nada de descrição.
    #[cfg(unix)]
    #[test]
    fn a_launch_without_secrets_stays_as_it_was() {
        let argv = new_session_argv(&machine(), &claude(vec![("HANGAR_JEV".into(), "on".into())], None));
        let (private, contents) = private_launch(argv.clone(), Path::new("/nope"));
        assert_eq!((private, contents), (argv, None));
    }



    /// Só o `new-session` sai do Job do servidor: o psmux sobe o servidor da sessão a partir dele, e
    /// dentro do Job a sessão morreria no reinício do backend.
    #[test]
    fn only_new_session_breaks_away_from_the_server_job() {
        let args = |cmd: &str| vec![cmd.to_owned(), "-d".to_owned()];
        assert_eq!(creation_flags(&args("new-session")), 0x0100_0000);
        for cmd in ["has-session", "send-keys", "kill-session", "list-sessions"] {
            assert_eq!(creation_flags(&args(cmd)), 0, "{cmd}");
        }
    }


    /// Comando do multiplexador que falha (fora a ausência esperada) ou passa de 1 s vai ao
    /// diário como `mux.comando`, sem argv nem stderr.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_mux_command_goes_to_the_diary() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = dir.path().join("tmux");
        hangar_core::terminal_process::write_test_executable(&tmux, concat!("#!/bin/sh\ncase \"$1\" in new-session) echo 'create window failed: fork failed' >&2; exit 1;; ",
            "send-keys) echo 'texto digitado secreto' >&2; exit 1;; has-session) echo \"can't find session: x\" >&2; exit 1;; esac\n"));
        let diary = dir.path().join("diario");
        let mux = ProcessMux { diary: Some(diary.clone()), ..ProcessMux::default() };
        let tmux = tmux.to_string_lossy().into_owned();
        mux.run(vec![tmux.clone(), "has-session".into(), "-t".into(), "=x".into()]).await;
        mux.run(vec![tmux.clone(), "new-session".into(), "-d".into(), "-s".into(), "s1".into()]).await;
        mux.run(vec![tmux, "send-keys".into(), "-t".into(), "=s1".into(), "argv secreto".into()]).await;
        let text: String = std::fs::read_dir(&diary).unwrap().flatten().map(|f| std::fs::read_to_string(f.path()).unwrap()).collect();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2, "a ausência esperada do has-session não entra: {text}");
        assert_eq!((&lines[0]["evento"], &lines[0]["nivel"], &lines[0]["comando"], &lines[0]["retorno"], &lines[0]["erro_tipo"], &lines[0]["limite_ms"]),
            (&serde_json::json!("mux.comando"), &serde_json::json!("erro"), &serde_json::json!("new-session"), &serde_json::json!(1), &serde_json::json!("retorno"), &serde_json::json!(5000)));
        assert_eq!(lines[0]["stderr"], "create window failed: fork failed");
        assert_eq!(lines[1]["comando"], "send-keys");
        assert!(!text.contains("secreto"), "argv nunca, e stderr de comando com texto também não: {text}");
    }





    /// Com o pid do pane, a morte do comando é sinal: chega na hora, sem esperar a janela; vivo, a
    /// janela termina no prazo.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_pane_process_exit_is_a_signal_not_a_poll() {
        let pid_of = |child: &std::process::Child| MuxOutput { code: Some(0), stdout: format!("{}\n", child.id()), stderr: String::new() };
        let long = TerminalEnv { birth: Duration::from_secs(5), ..machine() };
        let mut dying = std::process::Command::new("sh").args(["-c", "sleep 0.1"]).spawn().unwrap();
        let mux = FakeMux::answering(vec![ok(), pid_of(&dying)]);
        let start = std::time::Instant::now();
        let error = spawn(&mux, &long, &claude(Vec::new(), None)).await.unwrap_err();
        assert_eq!(error.code, "terminal_morreu_ao_nascer");
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        dying.wait().unwrap();
        let mut living = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let short = TerminalEnv { birth: Duration::from_millis(300), ..machine() };
        let start = std::time::Instant::now();
        spawn(&FakeMux::answering(vec![ok(), pid_of(&living)]), &short, &claude(Vec::new(), None)).await.unwrap();
        assert!(start.elapsed() >= Duration::from_millis(300) && start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        living.kill().unwrap();
        living.wait().unwrap();
    }



    /// A sondagem do escopo (o `systemd-run` e a espera dele) roda fora do runtime: as outras tarefas
    /// seguem enquanto ela demora.
    #[tokio::test(flavor = "current_thread")]
    async fn the_scope_probe_does_not_hold_the_runtime() {
        let mux = ProcessMux { probe: || { std::thread::sleep(Duration::from_millis(300)); Vec::new() }, ..ProcessMux::default() };
        let env = TerminalEnv { program: "false".into(), ..machine() };
        let start = std::time::Instant::now();
        let ticker = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            start.elapsed()
        });
        let _ = spawn(&mux, &env, &claude(Vec::new(), None)).await;
        let ticked = ticker.await.unwrap();
        assert!(ticked < Duration::from_millis(250), "a outra tarefa esperou a sondagem: {ticked:?}");
    }

}
