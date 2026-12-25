//! Captura avulsa do pane: um processo do multiplexador por quadro. Serve a lista (sessão sem
//! chat aberto não tem cliente `-C`) e o `Monitor` no Windows, onde o `-C` segue desligado.
use std::ffi::OsString;
use std::time::Duration;

use super::monitor::{CaptureFailed, Frame, PoolCapture};
use crate::terminal_control::TerminalPool;
use hangar_core::terminal_state::analyze;

pub const TIMEOUT: Duration = Duration::from_secs(5);

/// O multiplexador chamado como processo: `capture-pane` e `has-session`.
pub struct MuxProcess { program: OsString, timeout: Duration }

/// Quadro da saída do `capture-pane`, não do código de retorno: o psmux sai com código ≠ 0 tendo
/// escrito o quadro. Sem saída, o código decide entre recusa e pane vazio. Byte que não decodifica
/// não é o pane; no Windows nem U+FFFD, que é o que o psmux põe no lugar do byte que ele não leu.
fn read_output(success: bool, stdout: &[u8]) -> Result<String, &'static str> {
    if stdout.is_empty() {
        return if success { Ok(String::new()) } else { Err("capture_refused") };
    }
    match std::str::from_utf8(stdout) {
        Ok(text) if !(cfg!(windows) && text.contains('\u{fffd}')) => Ok(text.to_owned()),
        _ => Err("capture_undecodable"),
    }
}

impl MuxProcess {
    pub fn new(program: impl Into<OsString>, timeout: Duration) -> Self { Self { program: program.into(), timeout } }

    async fn output(&self, args: &[&str]) -> Result<std::process::Output, &'static str> {
        let mut command = crate::terminal_input::child_command(&self.program);
        command.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
        match tokio::time::timeout(self.timeout, command.output()).await {
            Err(_) => Err("capture_timeout"),
            Ok(Err(_)) => Err("capture_spawn_failed"),
            Ok(Ok(out)) => Ok(out),
        }
    }

    /// Só o `capture-pane`: quem chama decide se confere a sessão.
    pub async fn capture(&self, target: &str) -> Result<String, &'static str> { self.capture_lines(target, 200).await }

    /// `capture` com `lines` linhas de histórico acima da tela.
    pub async fn capture_lines(&self, target: &str, lines: u32) -> Result<String, &'static str> {
        let start = format!("-{lines}");
        if let Some(done) = self.direct_capture(target, &start).await { return done; }
        let out = self.output(&["capture-pane", "-p", "-t", target, "-S", &start]).await?;
        read_output(out.status.success(), &out.stdout)
    }

    /// No Windows, um `tmux.exe` por quadro passa de 1 s com a máquina carregada; o servidor do psmux
    /// que a lista conferiu responde direto. Ele responde OK até para alvo que sumiu (vazio, ou
    /// `ERROR: can't find pane`): esses e as falhas seguem pelo CLI, que separa recusa de pane vazio.
    /// Prazo estourado não segue: o CLI pagaria outro prazo inteiro na mesma máquina carregada.
    async fn direct_capture(&self, target: &str, start: &str) -> Option<Result<String, &'static str>> {
        if !cfg!(windows) { return None; }
        let base = target.strip_prefix('=')?.split(':').next()?.to_owned();
        let dir = crate::list::mux::verified_direct(&self.program, &base)?;
        let args = ["capture-pane", "-p", "-t", target, "-S", start].map(str::to_owned);
        let deadline = std::time::Instant::now() + self.timeout;
        let code = match tokio::task::spawn_blocking(move || hangar_psmux::command(&dir, &base, &args, deadline)).await {
            Ok(Ok(stdout)) => return read_output(true, &stdout).ok()
                .filter(|text| !text.is_empty() && !text.starts_with("ERROR: ")).map(Ok),
            Ok(Err(failure)) if failure.code == "psmux_direct_timeout" => return Some(Err("capture_timeout")),
            Ok(Err(failure)) => failure.code,
            Err(_) => "psmux_direct_panicked",
        };
        if hangar_core::warn_limit::allow(Some(target), code) {
            tracing::warn!(code, session = target, "captura direta do psmux falhou; segue pelo CLI");
        }
        None
    }

    /// `None` = o multiplexador não respondeu, que não é sessão morta.
    pub async fn has_session(&self, name: &str) -> Option<bool> {
        self.output(&["has-session", "-t", &format!("={name}")]).await.ok().map(|out| out.status.success())
    }

    /// `kill-session` confirmado pelo `has-session`: o psmux às vezes responde 0 e não derruba.
    /// `Some(true)` = a sessão saiu; `None` = o multiplexador não respondeu. No psmux o `=` não vale no
    /// `kill-session` e o nome cru já é exato (`tmux.alvo_de_kill`).
    pub async fn kill_session(&self, name: &str) -> Option<bool> {
        let target = if cfg!(windows) { name.to_owned() } else { format!("={name}") };
        let _ = self.output(&["kill-session", "-t", &target]).await;
        self.has_session(name).await.map(|alive| !alive)
    }

    /// `rename-session` com alvo exato (`=` vale no psmux também). `Some(true)` = renomeou; `None` = o
    /// multiplexador não respondeu, e o rename pode ou não ter acontecido. O psmux SOBRESCREVE uma
    /// sessão viva com o nome novo em vez de recusar: lá o destino ocupado é conferido antes.
    pub async fn rename_session(&self, old: &str, new: &str) -> Option<bool> {
        if cfg!(windows) && self.has_session(new).await? { return Some(false); }
        self.output(&["rename-session", "-t", &format!("={old}"), new]).await.ok().map(|out| out.status.success())
    }

    /// Comando avulso; `Err` = o multiplexador não respondeu.
    pub async fn run(&self, args: &[&str]) -> Result<std::process::Output, &'static str> { self.output(args).await }

    /// Sessão marcada `@cp_hidden`: o shell `term-<nome>` que o app abriu.
    pub async fn is_hidden(&self, name: &str) -> bool {
        self.output(&["show-options", "-v", "-t", &format!("={name}:"), "@cp_hidden"]).await
            .is_ok_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "1")
    }

    /// Captura que, recusada ou vazia, separa a sessão que sumiu da que falhou: o psmux aceita
    /// comando que não executa, e o vazio de uma sessão morta não pode virar pane parado.
    pub async fn capture_checked(&self, name: &str, target: &str) -> Result<String, &'static str> {
        self.capture_checked_lines(name, target, 200).await
    }

    pub async fn capture_checked_lines(&self, name: &str, target: &str, lines: u32) -> Result<String, &'static str> {
        match self.capture_lines(target, lines).await {
            Err("capture_refused") => Err(match self.has_session(name).await {
                Some(false) => "capture_session_missing",
                Some(true) => "capture_refused",
                None => "capture_mux_no_answer",
            }),
            Ok(text) if text.is_empty() && self.has_session(name).await == Some(false) => Err("capture_session_missing"),
            other => other,
        }
    }
}

/// Fonte de quadro do `Monitor`: cliente `-C` em processo; no Windows, um `capture-pane` por rodada.
pub enum PaneCapture {
    Pool(PoolCapture),
    Process { mux: MuxProcess, target: String },
}

impl PaneCapture {
    pub fn new(pool: TerminalPool, program: impl Into<OsString>, name: &str, binding: &str, target: String) -> Self {
        // `terminal_control` recusa o `-C` no Windows.
        if cfg!(windows) { Self::process(program, target) } else { Self::Pool(PoolCapture::new(pool, name, binding, target)) }
    }

    /// Como `new`, com consumidor próprio no pool (captura avulsa que não pode soltar o do `Monitor`).
    pub fn with_consumer(pool: TerminalPool, consumer: String, program: impl Into<OsString>, name: &str, binding: &str, target: String) -> Self {
        if cfg!(windows) { Self::process(program, target) } else { Self::Pool(PoolCapture::with_consumer(pool, consumer, name, binding, target)) }
    }

    pub fn process(program: impl Into<OsString>, target: String) -> Self {
        Self::Process { mux: MuxProcess::new(program, TIMEOUT), target }
    }

    /// Falha do processo não tem tentativa guardada: cada rodada é uma tentativa nova.
    pub async fn capture(&self) -> Result<Frame, CaptureFailed> {
        match self {
            Self::Pool(pool) => pool.capture().await,
            Self::Process { mux, target } => match mux.capture(target).await {
                Ok(text) => Ok(Frame { analysis: analyze(&text), text }),
                Err(code) => Err(CaptureFailed { code: code.to_owned(), attempt: None }),
            },
        }
    }

    pub async fn capture_shadow(&self) -> Result<Frame, CaptureFailed> {
        match self {
            Self::Pool(pool) => pool.capture_shadow().await,
            Self::Process { .. } => self.capture().await,
        }
    }

    pub async fn subscribe(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        match self {
            Self::Pool(pool) => pool.subscribe().await,
            Self::Process { .. } => None,
        }
    }

    pub async fn release(&self) {
        if let Self::Pool(pool) = self { pool.release().await }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use hangar_api::state::StateEvent;
    use tokio::sync::Notify;

    use hangar_terminal_monitor::facts::Dead;
    use crate::state::monitor::{FileFacts, Monitor, RoundFacts, Sources};

    const IDLE: &str = "● pronto\n────────────\n❯\n────────────\n🤖 Opus 4.5\n";

    /// Multiplexador falso: `capture-pane` escreve `frame` e sai com `capture_rc`; `has-session`
    /// sai com `has_rc` (`HANG`: não responde) e deixa uma linha em `calls`.
    struct Fake { dir: tempfile::TempDir, program: PathBuf }

    const HANG: i32 = -1;

    impl Fake {
        fn new(frame: &[u8], capture_rc: i32, has_rc: i32) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let out = dir.path().join("frame");
            #[cfg(windows)]
            let calls = dir.path().join("calls");
            std::fs::write(&out, frame).unwrap();
            #[cfg(unix)]
            let program = {
                let path = dir.path().join("fake-tmux");
                std::fs::write(dir.path().join("capture-rc"), capture_rc.to_string()).unwrap();
                std::fs::write(dir.path().join("has-rc"), has_rc.to_string()).unwrap();
                // Spawns paralelos não podem herdar um descritor escritor do executável.
                std::os::unix::fs::symlink(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/mux_capture.sh"), &path).unwrap();
                path
            };
            #[cfg(windows)]
            let program = {
                let has_exit = if has_rc == HANG { "ping -n 6 127.0.0.1 >nul\r\n  exit /b 0".to_owned() } else { format!("exit /b {has_rc}") };
                let path = dir.path().join("fake-psmux.cmd");
                std::fs::write(&path, format!("@echo off\r\nif \"%1\"==\"has-session\" (\r\n  echo has>>\"{}\"\r\n  {has_exit}\r\n)\r\nif \"%1\"==\"capture-pane\" (\r\n  type \"{}\"\r\n  exit /b {capture_rc}\r\n)\r\nexit /b 99\r\n",
                    calls.display(), out.display())).unwrap();
                path
            };
            Self { dir, program }
        }
        fn mux(&self) -> MuxProcess { MuxProcess::new(&self.program, TIMEOUT) }
        fn has_calls(&self) -> usize {
            std::fs::read_to_string(self.dir.path().join("calls")).map_or(0, |s| s.lines().count())
        }
    }

    #[tokio::test]
    async fn psmux_reads_output_not_exit_code() {
        // O psmux sai com código ≠ 0 tendo escrito o quadro: vale o quadro, sem conferir a sessão.
        let fake = Fake::new(IDLE.as_bytes(), 1, 0);
        assert_eq!(fake.mux().capture("=s:").await.as_deref(), Ok(IDLE));
        assert_eq!(fake.mux().capture_checked("s", "=s:").await.as_deref(), Ok(IDLE));
        let list = crate::list::classify::MuxCapture::new(&fake.program, TIMEOUT, Default::default());
        use crate::list::classify::CaptureSource;
        assert_eq!(list.capture("s").await.map_err(|e| e.code).as_deref(), Ok(IDLE), "a lista lê pela mesma fonte");
        assert_eq!(fake.has_calls(), 0, "quadro bom não abre outro processo");
        // Sem saída e com código ≠ 0 é recusa, não pane vazio.
        let refused = Fake::new(b"", 1, 0);
        assert_eq!(refused.mux().capture("=s:").await, Err("capture_refused"));
        // Sem saída e código 0 é o pane vazio; o `Monitor` confere a sessão no quadro vazio.
        let empty = Fake::new(b"", 0, 0);
        assert_eq!(empty.mux().capture("=s:").await.as_deref(), Ok(""));
    }

    #[tokio::test]
    async fn replacement_char_frame_not_good() {
        let mut bytes = IDLE.as_bytes().to_vec();
        bytes.extend_from_slice(b"\xff\xfe torto\n");
        let fake = Fake::new(&bytes, 0, 0);
        assert_eq!(fake.mux().capture("=s:").await, Err("capture_undecodable"));
        let list = crate::list::classify::MuxCapture::new(&fake.program, TIMEOUT, Default::default());
        use crate::list::classify::CaptureSource;
        assert_eq!(list.capture("s").await.map_err(|e| e.code), Err("capture_undecodable"));
        let failed = PaneCapture::process(&fake.program, "=s:".into()).capture().await.unwrap_err();
        assert_eq!((failed.code.as_str(), failed.attempt), ("capture_undecodable", None));
        // U+FFFD bem formado é texto do pane fora do Windows; lá é o byte que o psmux não leu.
        let shown = format!("{IDLE}� no log\n");
        let fake = Fake::new(shown.as_bytes(), 0, 0);
        let want = if cfg!(windows) { Err("capture_undecodable") } else { Ok(shown.clone()) };
        assert_eq!(fake.mux().capture("=s:").await, want);
    }

    #[tokio::test]
    async fn missing_vs_failed_by_has_session() {
        let gone = Fake::new(b"", 1, 1);
        assert_eq!(gone.mux().capture_checked("s", "=s:").await, Err("capture_session_missing"));
        assert_eq!(gone.has_calls(), 1);
        let failed = Fake::new(b"", 1, 0);
        assert_eq!(failed.mux().capture_checked("s", "=s:").await, Err("capture_refused"));
        let list = crate::list::classify::MuxCapture::new(&gone.program, TIMEOUT, Default::default());
        use crate::list::classify::CaptureSource;
        assert_eq!(list.capture("s").await.map_err(|e| e.code), Err("capture_session_missing"));
        assert_eq!(gone.mux().has_session("s").await, Some(false));
        assert_eq!(failed.mux().has_session("s").await, Some(true));
        assert_eq!(MuxProcess::new("/nonexistent/psmux", TIMEOUT).has_session("s").await, None, "sem resposta não é sessão morta");
        // Vazio com código 0 também confere: o psmux aceita comando que não executa.
        let vanished = Fake::new(b"", 0, 1);
        assert_eq!(vanished.mux().capture_checked("s", "=s:").await, Err("capture_session_missing"));
        let blank = Fake::new(b"", 0, 0);
        assert_eq!(blank.mux().capture_checked("s", "=s:").await.as_deref(), Ok(""));
        // Recusa com o multiplexador calado no `has-session` não é recusa conferida. O prazo cobre também o
        // `capture-pane`, que em máquina carregada demora a nascer; o `has-session` calado do Windows dura ~5 s.
        let silent = Fake::new(b"", 1, HANG);
        let mux = MuxProcess::new(&silent.program, Duration::from_secs(2));
        assert_eq!(mux.capture_checked("s", "=s:").await, Err("capture_mux_no_answer"));
    }

    #[test]
    fn monitor_windows_uses_subprocess() {
        let capture = PaneCapture::new(TerminalPool::new(), "tmux", "s", "sid", "=s:".into());
        assert_eq!(matches!(capture, PaneCapture::Process { .. }), cfg!(windows), "-C só fora do Windows");
    }

    struct Src { capture: PaneCapture, events: Mutex<Vec<StateEvent>>, wake: Arc<Notify> }

    struct MonitorSource(Arc<Src>);

    impl std::ops::Deref for MonitorSource {
        type Target = Src;
        fn deref(&self) -> &Src { &self.0 }
    }

    impl Sources for MonitorSource {
        fn is_diagnostic(&self, code: &str) -> bool { crate::problem_gate::is_diagnostic(code) }
        fn preview_seen(&self) {}

        fn name(&self) -> &str { "s" }
        fn sid(&self) -> Option<String> { Some("sid".into()) }
        fn epoch(&self) -> u64 { 0 }
        fn wake(&self) -> Arc<Notify> { self.wake.clone() }
        async fn facts(&self) -> RoundFacts { RoundFacts::default() }
        async fn capture(&self) -> Result<Frame, CaptureFailed> { self.capture.capture().await }
        async fn has_session(&self) -> Option<bool> { Some(true) }
        async fn dead(&self) -> Result<Dead, String> { Ok(Dead::Ok) }
        async fn observe_permission(&self, _: &str, mode: &str) -> Result<(String, String), String> { Ok((mode.into(), "manual".into())) }
        async fn files(&self, _: Option<&str>) -> FileFacts { FileFacts::default() }
        async fn publish(&self, event: StateEvent) -> bool { self.events.lock().unwrap().push(event); true }
        fn hub_wake(&self) -> Arc<Notify> { Arc::default() }
        async fn emit(&self, _: &'static str, _: serde_json::Value) -> bool { true }
        fn runtime_wake(&self) -> Arc<Notify> { Arc::default() }
        fn runtime_problem(&self) -> Option<(String, String)> { None }
        async fn ask_payload(&self) -> Result<Option<hangar_api::ask::AskQuestion>, String> { Ok(None) }
        fn deliverable(&self) {}
        fn trust_dialog(&self) {}
        async fn preview_capture(&self) -> Option<Result<Frame, CaptureFailed>> { None }
        async fn preview_files(&self, _: &str) -> Vec<crate::state::preview::HookFile> { Vec::new() }
        fn committed(&self) -> Option<Arc<str>> { None }
        fn committed_known(&self) -> bool { true }
        async fn publish_preview(&self, _: hangar_api::preview::PreviewEvent) -> bool { true }
        fn wall(&self) -> f64 { crate::state::monitor::wall_now() }
    }

    #[tokio::test]
    async fn monitor_reduces_subprocess_frame() {
        // O psmux sai com código ≠ 0: o `Monitor` reduz o quadro, sem problema de observação.
        let fake = Fake::new(IDLE.as_bytes(), 1, 0);
        let src = Arc::new(Src { capture: PaneCapture::process(&fake.program, "=s:".into()), events: Mutex::default(), wake: Arc::default() });
        let task = tokio::spawn(Monitor::new(MonitorSource(src.clone())).run());
        let event = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(e) = src.events.lock().unwrap().first().cloned() { return e; }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.expect("o Monitor publicou");
        task.abort();
        assert_eq!((event.state.as_str(), event.problema), ("idle", None));
    }
}

#[cfg(all(test, windows))]
mod psmux_direct_tests {
    use super::{MuxProcess, TIMEOUT};
    use std::io::{BufRead, BufReader, Write};

    /// Servidor de sessão falso: responde ao `list-panes` da conferência e ao `capture-pane` com `body`.
    fn server(dir: &std::path::Path, base: &str, body: &'static str) -> std::thread::JoinHandle<Vec<String>> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::fs::write(dir.join(format!("{base}.port")), listener.local_addr().unwrap().port().to_string()).unwrap();
        std::fs::write(dir.join(format!("{base}.key")), "k").unwrap();
        std::thread::spawn(move || (0..2).map(|_| {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut auth, mut cmd) = (String::new(), String::new());
            reader.read_line(&mut auth).unwrap(); reader.read_line(&mut cmd).unwrap();
            let reply = if cmd.starts_with("list-panes") { "main\n".to_owned() } else { body.to_owned() };
            (&stream).write_all(format!("OK\n{reply}").as_bytes()).unwrap();
            cmd
        }).collect())
    }

    fn verify(program: &str, dir: &std::path::Path) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let listing = hangar_psmux::list_panes(dir, "#{session_name}", until).unwrap();
        crate::list::mux::verify_for_test(program, dir, listing.servers);
    }

    #[tokio::test]
    async fn a_verified_session_is_captured_without_opening_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let seen = server(dir.path(), "main", "quadro\n");
        verify("missing-capture-mux", dir.path());
        // O programa não existe: o quadro só pode ter vindo do servidor.
        let text = MuxProcess::new("missing-capture-mux", TIMEOUT).capture("=main:").await.unwrap();
        assert_eq!(text, "quadro\n");
        assert!(seen.join().unwrap()[1].starts_with("\"capture-pane\""));
    }

    /// R3-10: o espelho do terminal (`state::pane`) lê pelo servidor do psmux com o histórico que pediu,
    /// sem abrir o `tmux.exe` (um por leitura custava ~350 ms).
    #[tokio::test]
    async fn the_mirror_reads_the_requested_history_through_the_psmux_server() {
        let dir = tempfile::tempdir().unwrap();
        let seen = server(dir.path(), "main", "quadro\n");
        verify("missing-capture-mux-5", dir.path());
        let text = MuxProcess::new("missing-capture-mux-5", TIMEOUT).capture_checked_lines("main", "=main:", 777).await.unwrap();
        assert_eq!(text, "quadro\n");
        let capture = &seen.join().unwrap()[1];
        assert!(capture.starts_with("\"capture-pane\"") && capture.contains("\"-777\""), "{capture}");
    }

    /// O servidor não recusa alvo inexistente: quadro vazio volta ao CLI, que separa recusa de pane vazio.
    #[tokio::test]
    async fn an_empty_direct_frame_falls_back_to_the_cli() {
        let dir = tempfile::tempdir().unwrap();
        let seen = server(dir.path(), "main", "");
        verify("missing-capture-mux-2", dir.path());
        let failed = MuxProcess::new("missing-capture-mux-2", TIMEOUT).capture("=main:").await.unwrap_err();
        assert_eq!(failed, "capture_spawn_failed");
        seen.join().unwrap();
    }

    /// Pane que sumiu: o servidor responde OK com o erro no lugar do quadro, e quem recusa é o CLI.
    #[tokio::test]
    async fn a_missing_pane_reply_is_not_a_frame() {
        let dir = tempfile::tempdir().unwrap();
        let seen = server(dir.path(), "main", "ERROR: can't find pane: 7\n");
        verify("missing-capture-mux-3", dir.path());
        let failed = MuxProcess::new("missing-capture-mux-3", TIMEOUT).capture("=main:0.7").await.unwrap_err();
        assert_eq!(failed, "capture_spawn_failed");
        seen.join().unwrap();
    }

    /// Servidor calado: a captura falha no prazo dela, sem gastar outro prazo inteiro no CLI.
    #[tokio::test]
    async fn a_silent_server_times_out_without_the_cli() {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::fs::write(dir.path().join("main.port"), listener.local_addr().unwrap().port().to_string()).unwrap();
        std::fs::write(dir.path().join("main.key"), "k").unwrap();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let silent = std::thread::spawn(move || {
            {
                let (listing, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(listing.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap(); reader.read_line(&mut line).unwrap();
                (&listing).write_all(b"OK\nmain\n").unwrap();
            }
            let (_capture, _) = listener.accept().unwrap();
            let _ = held.recv();
        });
        verify("missing-capture-mux-4", dir.path());
        let failed = MuxProcess::new("missing-capture-mux-4", std::time::Duration::from_millis(500)).capture("=main:").await.unwrap_err();
        assert_eq!(failed, "capture_timeout");
        drop(release);
        silent.join().unwrap();
    }
}

#[cfg(all(test, windows))]
mod kill_target_tests {
    use super::*;

    /// R1-05: no psmux o `=` não vale no `kill-session` e o nome cru já é exato (`tmux.alvo_de_kill`): o
    /// alvo é `nome`, nunca `=nome`, e a confirmação pergunta pela sessão exata.
    #[tokio::test]
    async fn r1_05_psmux_kills_by_the_raw_name() {
        let dir = tempfile::tempdir().unwrap();
        let calls = dir.path().join("calls");
        let program = dir.path().join("fake-psmux.cmd");
        std::fs::write(&program, format!("@echo off\r\necho %*>>\"{}\"\r\nif \"%1\"==\"has-session\" exit /b 1\r\nexit /b 0\r\n",
            calls.display())).unwrap();
        assert_eq!(MuxProcess::new(&program, TIMEOUT).kill_session("nome").await, Some(true), "saiu");
        let seen = std::fs::read_to_string(&calls).unwrap();
        // O Rust põe aspas no argumento com `=` ao chamar um `.cmd`; o `%*` as mostra, mas o argv é o mesmo.
        let seen: Vec<String> = seen.lines().map(|line| line.trim().replace("\"=nome\"", "=nome")).collect();
        assert_eq!(seen, ["kill-session -t nome", "has-session -t =nome"]);
    }
}
