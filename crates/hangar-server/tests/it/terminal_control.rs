use hangar_server::terminal_control::{CaptureRequest, ControlEvent, ControlParser, FrameIdentity, TerminalPool, Limits};
use std::{path::PathBuf, process::Command, time::Duration};

fn request(consumer: &str) -> CaptureRequest {
    CaptureRequest { consumer: consumer.into(), name: "fixture".into(), provider: "claude".into(),
        binding: "conversation-a".into(), target: "=fixture:".into(), started: 42.5,
        lines: 200, colors: false, join: false }
}

#[test]
fn fragmented_frames_preserve_percent_body_and_exact_blank_lines() {
    let mut parser = ControlParser::default();
    let mut events = Vec::new();
    for chunk in b"%begin 1 7 0\n%begin exemplo literal\n%end 1 8 0\n\na\n%end 1 7 0\n".chunks(2) {
        events.extend(parser.push(chunk).unwrap());
    }
    assert_eq!(events, vec![ControlEvent::Frame { identity: FrameIdentity { timestamp: 1, command: 7, flags: 0 }, text: "%begin exemplo literal\n%end 1 8 0\n\na\n".into(), error: false }]);
}

#[test]
fn output_notifications_are_ignored_without_consuming_frame_body() {
    let mut parser = ControlParser::default();
    assert_eq!(parser.push(b"%output %3 ol\\303\\241\\134\n%begin 2 8 0\n%output %4 literal\n%error 2 8 0\n").unwrap(), vec![
        ControlEvent::Frame { identity: FrameIdentity { timestamp: 2, command: 8, flags: 0 }, text: "%output %4 literal\n".into(), error: true },
    ]);
}

#[test]
fn invalid_utf8_and_oversized_or_unfinished_frames_are_errors() {
    let mut parser = ControlParser::default();
    assert!(parser.push(b"%begin 1 1 0\n\xff\n%end 1 1 0\n").is_err());
    let mut parser = ControlParser::default();
    assert!(parser.push(&vec![b'a'; 1024 * 1024 + 1]).is_err());
    let mut parser = ControlParser::default();
    parser.push(b"%begin 1 1 0\nbody\n").unwrap();
    assert!(parser.finish().is_err());
}

#[cfg(unix)]
struct IsolatedTmux { _dir: tempfile::TempDir, socket: PathBuf, label: String }
#[cfg(unix)]
impl IsolatedTmux {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("tmux.sock");
        let label = format!("hangar-test-{}", dir.path().file_name().unwrap().to_string_lossy());
        let mut server = Self { _dir: dir, socket, label };
        server.run(&["-f", "/dev/null", "new-session", "-d", "-s", "fixture", "-x", "120", "-y", "30", "-e", "HANGAR_PROBE=kept", "cat"]);
        server.socket = PathBuf::from(server.run(&["display-message", "-p", "#{socket_path}"]).trim());
        server
    }
    fn run(&self, args: &[&str]) -> String {
        let output = Command::new("tmux").arg("-u").arg("-L").arg(&self.label).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }
    fn clients(&self) -> String { self.run(&["list-clients", "-t", "=fixture", "-F", "#{client_pid}\t#{client_control_mode}\t#{client_tty}"]) }
    fn pool(&self) -> TerminalPool { TerminalPool::with_program("tmux", Some(self.socket.clone()), Limits::default()) }
    async fn await_text(&self, pool: &TerminalPool, r: &CaptureRequest, text: &str) -> String {
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let value = pool.capture(r.clone()).await.unwrap().text;
                if value.contains(text) { break value; }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap()
    }
}
#[cfg(unix)]
impl Drop for IsolatedTmux { fn drop(&mut self) { let _ = Command::new("tmux").arg("-L").arg(&self.label).arg("kill-server").output(); } }

#[cfg(unix)]
#[tokio::test]
async fn isolated_clients_share_pid_and_last_release_reaps_only_observer() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    let before = server.run(&["display-message", "-p", "-t", "=fixture:", "#{pane_width}x#{pane_height}"]);
    let env = server.run(&["show-environment", "-t", "=fixture", "HANGAR_PROBE"]);
    let r = request("state");
    let captured = pool.capture(r.clone()).await.unwrap();
    assert_eq!(captured.binding, "conversation-a");
    assert_eq!(captured.started, 42.5);
    let clients = server.clients();
    assert_eq!(clients.lines().count(), 1);
    assert!(clients.ends_with("\t1\t\n"), "{clients}");
    pool.acquire(request("preview")).await.unwrap();
    pool.capture(r).await.unwrap();
    assert_eq!(server.clients(), clients);
    pool.release("state").await.unwrap();
    assert_eq!(server.clients(), clients);
    pool.release("preview").await.unwrap();
    assert_eq!(server.clients(), "");
    assert_eq!(server.run(&["display-message", "-p", "-t", "=fixture:", "#{pane_width}x#{pane_height}"]), before);
    assert_eq!(server.run(&["show-environment", "-t", "=fixture", "HANGAR_PROBE"]), env);
    pool.release("unknown").await.unwrap();
    assert_eq!(server.clients(), "");
}

#[cfg(unix)]
#[tokio::test]
async fn canonical_capture_matches_tmux_history_ansi_join_blanks_and_literal_percent() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    server.run(&["respawn-pane", "-k", "-t", "=fixture:", "python3 -u -c 'import sys,time; print(\"\\n\".join(\"history-%d\"%i for i in range(40))); print(\"%begin exemplo literal\"); print(\"\\x1b[31molá\\x1b[0m\"); print(\"wrap-\"+\"x\"*250); print(\"\\nblank\\n\"); time.sleep(30)'"]);
    let mut r = request("state");
    server.await_text(&pool, &r, "blank").await;
    for (colors, join) in [(false, false), (true, false), (false, true), (true, true)] {
        r.colors = colors; r.join = join;
        let result = pool.capture(r.clone()).await.unwrap();
        let mut args = vec!["capture-pane", "-p", "-t", "=fixture:", "-S", "-200"];
        if colors { args.push("-e"); }
        if join { args.push("-J"); }
        assert_eq!(result.text, server.run(&args));
        assert!(result.text.contains("%begin exemplo literal"));
        assert!(result.text.contains("history-0"));
    }
    server.run(&["resize-window", "-t", "=fixture:", "-x", "90", "-y", "22"]);
    assert_eq!(pool.capture(r).await.unwrap().text, server.run(&["capture-pane", "-p", "-e", "-J", "-t", "=fixture:", "-S", "-200"]));
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn invalid_requests_and_exact_target_changes_never_reuse_old_capture() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    let mut r = request("state");
    let original = server.run(&["display-message", "-p", "-t", "=fixture:", "#{pane_id}"]).trim().to_owned();
    r.target = original.clone();
    pool.capture(r.clone()).await.unwrap();
    server.run(&["split-window", "-d", "-t", "=fixture:", "cat"]);
    server.run(&["kill-pane", "-t", &original]);
    assert!(pool.capture(r.clone()).await.is_err());
    for invalid in ["=fixture:\nkill-server", "$(kill-server)", "=fixture:;kill-server"] {
        r.target = invalid.into();
        assert!(pool.capture(r.clone()).await.is_err());
    }
    r.target = "=fixture:".into(); r.started = f64::NAN;
    assert!(pool.capture(r).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn idle_expiry_is_not_postponed_by_continuous_output() {
    let server = IsolatedTmux::new();
    server.run(&["respawn-pane", "-k", "-t", "=fixture:", "python3 -u -c 'import time; exec(\"while True:\\n print(\\\"stream\\\"); time.sleep(.01)\")'"]);
    let limits = Limits { lease: Duration::from_millis(200), ..Limits::default() };
    let pool = TerminalPool::with_program("tmux", Some(server.socket.clone()), limits);
    pool.acquire(request("state")).await.unwrap();
    assert_eq!(server.clients().lines().count(), 1);
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(server.clients(), "");
    assert!(server.run(&["display-message", "-p", "-t", "=fixture:", "#{pane_pid}"]).trim().parse::<u32>().is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn child_startup_timeout_and_eof_are_errors_and_reaped() {
    
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake");
    for body in ["#!/bin/sh\nexec sleep 30\n", "#!/bin/sh\nexit 0\n"] {
        crate::write_executable(&script, body);
        let limits = Limits { startup: Duration::from_millis(100), command: Duration::from_millis(100), ..Limits::default() };
        let pool = TerminalPool::with_program(script.clone(), None, limits);
        assert!(tokio::time::timeout(Duration::from_secs(2), pool.capture(request("state"))).await.unwrap().is_err());
    }
}

#[cfg(unix)]
fn fake_observer(mode: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("observer");
    let pid = dir.path().join("pid");
    let log = dir.path().join("commands");
    std::fs::write(dir.path().join("mode"), mode).unwrap();
    // O executável fica só para leitura; criá-lo durante outros spawns pode causar ETXTBSY.
    std::os::unix::fs::symlink(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/terminal_observer.py"), &program).unwrap();
    (dir, program, pid, log)
}

#[cfg(unix)]
fn process_exists(pid: &str) -> bool {
    Command::new("kill").args(["-0", pid]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap().success()
}

#[cfg(unix)]
#[tokio::test]
async fn command_timeout_active_eof_protocol_error_and_bad_utf8_discard_observer() {
    for mode in ["timeout", "eof", "utf8", "error"] {
        let (_dir, program, pid_file, _) = fake_observer(mode);
        let limits = Limits { startup: Duration::from_millis(500), command: Duration::from_millis(150), ..Limits::default() };
        let pool = TerminalPool::with_program(program, None, limits);
        pool.acquire(request("state")).await.unwrap();
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        assert!(process_exists(&pid));
        let error = pool.capture(request("state")).await.unwrap_err();
        assert!(matches!(error.0, "terminal command timeout" | "terminal observer EOF" | "invalid frame UTF-8" | "tmux command failed"), "{mode}: {error}");
        tokio::time::timeout(Duration::from_secs(2), async {
            while process_exists(&pid) { tokio::time::sleep(Duration::from_millis(10)).await; }
        }).await.unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ansi_queries_do_not_write_to_terminal_and_final_release_reaps_child() {
    let (_dir, program, pid_file, log) = fake_observer("normal");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    assert_eq!(pool.capture(request("state")).await.unwrap().text, "ready\n\n\n\n");
    let pid = std::fs::read_to_string(pid_file).unwrap();
    pool.release("state").await.unwrap();
    assert!(!process_exists(&pid));
    let commands = std::fs::read_to_string(log).unwrap();
    assert!(commands.lines().flat_map(|line| line.split(" ; ")).all(|command| command.starts_with("display-message -p -t ") || command.starts_with("capture-pane -p ") || command.starts_with("display-message -p HG_")));
    assert!(!commands.contains('\x1b'));
}

#[cfg(unix)]
#[tokio::test]
async fn persistent_observer_failures_do_not_spawn_on_every_capture_or_acquire() {
    for mode in ["static-error", "eof", "timeout"] {
        let (dir, program, _, _) = fake_observer(mode);
        let limits = Limits { startup: Duration::from_millis(500), command: Duration::from_millis(80), ..Limits::default() };
        let pool = TerminalPool::with_program(program, None, limits);
        assert!(pool.capture(request("state")).await.is_err(), "{mode}");
        for _ in 0..4 {
            assert!(pool.capture(request("state")).await.is_err());
            assert!(pool.acquire(request("preview")).await.is_err());
        }
        assert_eq!(std::fs::read_to_string(dir.path().join("spawns")).unwrap().lines().count(), 1, "{mode}: falha repetida abriu outro processo");
        let mut another = request("other"); another.name = "another".into(); another.target = "=another:".into();
        assert!(pool.capture(another).await.is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join("spawns")).unwrap().lines().count(), 2, "{mode}: outra sessão deve ter tentativa independente");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn literal_command_markers_work_without_tmux_34_flag() {
    let (_dir, program, _, log) = fake_observer("legacy");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    assert_eq!(pool.capture(request("state")).await.unwrap().text, "ready\n\n\n\n");
    let commands = std::fs::read_to_string(log).unwrap();
    assert!(!commands.contains("display-message -p -l "));
    assert!(commands.contains("HG_START_") && commands.contains("HG_END_"));
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn observer_retry_pause_grows_expires_and_resets_after_success() {
    let (dir, program, _, _) = fake_observer("static-error");
    let limits = Limits { retry: Duration::from_millis(100), ..Limits::default() };
    let pool = TerminalPool::with_program(program, None, limits);
    let count = || std::fs::read_to_string(dir.path().join("spawns")).unwrap().lines().count();
    assert!(pool.capture(request("state")).await.is_err());
    assert_eq!(count(), 1);
    tokio::time::sleep(Duration::from_millis(130)).await;
    assert!(pool.acquire(request("preview")).await.is_err());
    assert_eq!(count(), 2, "prazo expirado permite nova tentativa");
    tokio::time::sleep(Duration::from_millis(130)).await;
    assert!(pool.capture(request("state")).await.is_err());
    assert_eq!(count(), 2, "segunda falha deve esperar o dobro");
    tokio::time::sleep(Duration::from_millis(130)).await;
    std::fs::write(dir.path().join("mode"), "normal").unwrap();
    assert_eq!(pool.capture(request("state")).await.unwrap().text, "ready\n\n\n\n");
    assert_eq!(count(), 3);
    pool.release("state").await.unwrap();
    std::fs::write(dir.path().join("mode"), "static-error").unwrap();
    assert!(pool.capture(request("state")).await.is_err());
    assert_eq!(count(), 4);
    tokio::time::sleep(Duration::from_millis(130)).await;
    assert!(pool.capture(request("state")).await.is_err());
    assert_eq!(count(), 5, "sucesso deve repor a pausa inicial");
}

#[cfg(unix)]
#[tokio::test]
async fn successful_acquire_preserves_capture_failure_backoff_until_valid_capture() {
    let (dir, program, _, _) = fake_observer("error");
    let limits = Limits { retry: Duration::from_millis(250), ..Limits::default() };
    let pool = TerminalPool::with_program(program, None, limits);
    let count = || std::fs::read_to_string(dir.path().join("spawns")).unwrap().lines().count();
    assert!(pool.capture(request("state")).await.is_err());
    assert_eq!(count(), 1);
    tokio::time::sleep(Duration::from_millis(300)).await;
    pool.acquire(request("preview")).await.unwrap();
    assert_eq!(count(), 2);
    assert!(pool.capture(request("state")).await.is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pool.acquire(request("preview")).await.is_err());
    assert_eq!(count(), 2, "acquire bem-sucedido não deve repor a pausa inicial");
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(dir.path().join("mode"), "normal").unwrap();
    assert_eq!(pool.capture(request("state")).await.unwrap().text, "ready\n\n\n\n");
    assert_eq!(count(), 3);
    pool.release("state").await.unwrap();
    std::fs::write(dir.path().join("mode"), "error").unwrap();
    assert!(pool.capture(request("state")).await.is_err());
    assert_eq!(count(), 4);
    tokio::time::sleep(Duration::from_millis(300)).await;
    pool.acquire(request("preview")).await.unwrap();
    assert_eq!(count(), 5, "captura válida deve repor a pausa inicial");
    pool.release("preview").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn consumer_rebind_waits_for_old_release_without_blocking_another_session() {
    let (dir, program, _, _) = fake_observer("hold");
    let limits = Limits { startup: Duration::from_millis(500), command: Duration::from_millis(700), ..Limits::default() };
    let pool = TerminalPool::with_program(program, None, limits);
    pool.acquire(request("state")).await.unwrap();
    let old = pool.clone();
    let capture = tokio::spawn(async move { old.capture(request("state")).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while !dir.path().join("blocked").exists() { tokio::time::sleep(Duration::from_millis(5)).await; }
    }).await.unwrap();
    let migrating = pool.clone();
    let migration = tokio::spawn(async move {
        let mut r = request("state"); r.binding = "conversation-b".into();
        migrating.acquire(r).await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let releasing = pool.clone();
    let release = tokio::spawn(async move { releasing.release("state").await });
    let mut other = request("other"); other.name = "another".into(); other.target = "=another:".into();
    tokio::time::timeout(Duration::from_millis(250), async {
        pool.acquire(other.clone()).await.unwrap();
        assert_eq!(pool.capture(other).await.unwrap().text, "ready\n\n\n\n");
        pool.release("other").await.unwrap();
    }).await.expect("release da sessão A não pode prender acquire/capture/release da B");
    std::fs::write(dir.path().join("resume"), "yes").unwrap();
    capture.await.unwrap().unwrap();
    migration.await.unwrap().unwrap();
    release.await.unwrap().unwrap();
    let pids = std::fs::read_to_string(dir.path().join("spawns")).unwrap();
    for pid in pids.lines() { assert!(!process_exists(pid), "release concorrente deve alcançar o actor novo: {pid}"); }
}

#[cfg(unix)]
#[tokio::test]
async fn terminal_consumer_locks_are_bounded_and_reusable_after_release() {
    let (_dir, program, pid_file, _) = fake_observer("normal");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    for n in 0..256 { pool.acquire(request(&format!("consumer-{n}"))).await.unwrap(); }
    pool.release("not-active").await.unwrap();
    assert_eq!(pool.acquire(request("overflow")).await.unwrap_err().0, "too many terminal consumers");
    pool.release("consumer-0").await.unwrap();
    pool.acquire(request("overflow")).await.unwrap();
    for n in 1..256 { pool.release(&format!("consumer-{n}")).await.unwrap(); }
    pool.release("overflow").await.unwrap();
    assert!(!process_exists(&std::fs::read_to_string(pid_file).unwrap()));
    for n in 0..300 { pool.release(&format!("absent-{n}")).await.unwrap(); }
    pool.acquire(request("fresh")).await.unwrap();
    pool.release("fresh").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn terminal_actor_queue_is_bounded_while_capture_is_blocked() {
    let (dir, program, _, _) = fake_observer("hold");
    let limits = Limits { command: Duration::from_secs(2), ..Limits::default() };
    let pool = TerminalPool::with_program(program, None, limits);
    pool.acquire(request("state")).await.unwrap();
    let old = pool.clone();
    let capture = tokio::spawn(async move { old.capture(request("state")).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while !dir.path().join("blocked").exists() { tokio::time::sleep(Duration::from_millis(5)).await; }
    }).await.unwrap();
    let (completed, mut results) = tokio::sync::mpsc::channel(64);
    let mut tasks = Vec::new();
    for n in 0..64 {
        let (queued, completed) = (pool.clone(), completed.clone());
        tasks.push(tokio::spawn(async move {
            completed.send(queued.capture(request(&format!("queued-{n}"))).await).await.unwrap();
        }));
    }
    tokio::time::timeout(Duration::from_millis(250), async {
        for _ in 0..32 { assert_eq!(results.recv().await.unwrap().unwrap_err().0, "terminal queue full"); }
    }).await.expect("fila cheia deve recusar sem aguardar o comando preso");
    std::fs::write(dir.path().join("resume"), "yes").unwrap();
    capture.await.unwrap().unwrap();
    for _ in 0..32 { results.recv().await.unwrap().unwrap(); }
    for task in tasks { task.await.unwrap(); }
    for n in 0..64 { pool.release(&format!("queued-{n}")).await.unwrap(); }
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn unsolicited_queued_frames_never_supply_a_successful_capture() {
    let (_dir, program, _, _) = fake_observer("prefill");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    assert!(pool.capture(request("state")).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn late_fragmented_unsolicited_frame_never_serves_the_next_request() {
    let (_dir, program, _, _) = fake_observer("late");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    assert!(pool.capture(request("state")).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn capture_waits_for_end_marker_and_rejects_missing_or_wrong_end() {
    for mode in ["missing-end", "wrong-end", "late-end"] {
        let (dir, program, _, _) = fake_observer(mode);
        // Só os modos sem fim certo precisam ver o prazo vencer. No `late-end` o que se prova é a
        // captura esperar o fim atrasado; prazo curto ali só mede a velocidade do runner.
        let command = if mode == "late-end" { Duration::from_secs(5) } else { Duration::from_millis(250) };
        let limits = Limits { command, ..Limits::default() };
        let pool = TerminalPool::with_program(program, None, limits);
        let result = pool.capture(request("state")).await;
        if mode == "late-end" {
            assert_eq!(result.unwrap().text, "ready\n\n\n\n");
            assert!(dir.path().join("end-sent").exists());
            pool.release("state").await.unwrap();
        } else {
            assert!(matches!(result.unwrap_err().0, "terminal command timeout" | "terminal command marker mismatch"));
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn exact_full_line_without_newline_preserves_pending_wrap_cursor() {
    let server = IsolatedTmux::new();
    server.run(&["resize-window", "-t", "=fixture:", "-x", "80", "-y", "30"]);
    server.run(&["respawn-pane", "-k", "-t", "=fixture:", "python3 -u -c 'import sys,time; sys.stdout.write(\"x\"*80); sys.stdout.flush(); time.sleep(30)'"]);
    tokio::time::timeout(Duration::from_secs(3), async {
        while server.run(&["display-message", "-p", "-t", "=fixture:", "#{pane_width}\t#{cursor_x}"]) != "80\t80\n" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    let pool = server.pool();
    let text = pool.capture(request("state")).await.unwrap().text;
    assert_eq!(text, server.run(&["capture-pane", "-p", "-t", "=fixture:", "-S", "-200"]));
    assert!(text.starts_with(&format!("{}\n", "x".repeat(80))));
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn consumer_binding_change_reaps_old_actor_before_new_capture() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    let mut r = request("state");
    pool.capture(r.clone()).await.unwrap();
    let old_pid = server.clients().split('\t').next().unwrap().to_owned();
    r.binding = "conversation-b".into();
    let result = pool.capture(r).await.unwrap();
    assert_eq!(result.binding, "conversation-b");
    let new_pid = server.clients().split('\t').next().unwrap().to_owned();
    assert_ne!(old_pid, new_pid);
    #[cfg(unix)]
    assert!(!process_exists(&old_pid));
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn another_session_pane_and_changed_active_target_fail_without_substitution() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    let r = request("state");
    pool.capture(r.clone()).await.unwrap();
    server.run(&["split-window", "-t", "=fixture:", "cat"]);
    assert_eq!(pool.capture(r).await.unwrap_err().0, "terminal target changed");
    server.run(&["new-session", "-d", "-s", "other", "cat"]);
    let id = server.run(&["display-message", "-p", "-t", "=other:", "#{pane_id}"]).trim().to_owned();
    let mut r = request("other"); r.target = id;
    assert_eq!(pool.capture(r).await.unwrap_err().0, "invalid terminal metadata");
}

#[test]
fn invalid_notification_utf8_is_error() {
    let mut parser = ControlParser::default();
    assert!(parser.push(b"%notice \xff\n").is_err());
}

#[cfg(windows)]
#[tokio::test]
async fn windows_never_launches_tmux_or_psmux() {
    let pool = TerminalPool::with_program("does-not-exist", None, Limits::default());
    assert_eq!(pool.capture(request("state")).await.unwrap_err().0, "terminal control unavailable");
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn actual_alternate_screen_capture_and_numeric_session_keep_exact_target() {
    let server = IsolatedTmux::new();
    server.run(&["respawn-pane", "-k", "-t", "=fixture:", "python3 -u -c 'import sys,time; sys.stdout.write(\"main\\x1b[?1049h\\x1b[2J\\x1b[HALTERNATE\"); sys.stdout.flush(); time.sleep(30)'"]);
    let pool = server.pool();
    let r = request("state");
    server.await_text(&pool, &r, "ALTERNATE").await;
    assert_eq!(server.run(&["display-message", "-p", "-t", "=fixture:", "#{alternate_on}"]), "1\n");
    assert_eq!(pool.capture(r).await.unwrap().text, server.run(&["capture-pane", "-p", "-t", "=fixture:", "-S", "-200"]));
    server.run(&["new-session", "-d", "-s", "0", "python3 -u -c 'import time; print(\"NUMERIC_SESSION\"); time.sleep(30)'"]);
    let mut numeric = request("numeric"); numeric.name = "0".into(); numeric.target = "=0:".into();
    assert!(server.await_text(&pool, &numeric, "NUMERIC_SESSION").await.contains("NUMERIC_SESSION"));
    pool.release("numeric").await.unwrap();
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn each_round_has_one_canonical_capture_and_scope_proof() {
    let (_dir, program, _, log) = fake_observer("normal");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    pool.acquire(request("state")).await.unwrap();
    let before = std::fs::read_to_string(&log).unwrap();
    let captured = pool.capture(request("state")).await.unwrap();
    assert_eq!(captured.text, "ready\n\n\n\n");
    let after = std::fs::read_to_string(&log).unwrap();
    let round = &after[before.len()..];
    assert_eq!(round.lines().count(), 2, "scope proof and one canonical capture, without grade checkpoints");
    let commands: Vec<_> = round.lines().flat_map(|line| line.split(" ; ")).collect();
    assert_eq!(commands.len(), 6);
    assert_eq!(commands.iter().filter(|cmd| cmd.starts_with("capture-pane ")).count(), 1);
    assert!(!commands.iter().any(|cmd| cmd.contains("-S 0")));
    pool.release("state").await.unwrap();
}

#[test]
fn shadow_parser_decodes_output_extended_output_pause_and_notices() {
    let mut parser = ControlParser::with_shadow();
    let events = parser.push(
        b"%output %3 ol\\303\\241\\015\\012\n%extended-output %3 12 : hi\\033[31m!\n%pause %3\n%layout-change @0 abc\n",
    ).unwrap();
    assert_eq!(events, vec![
        ControlEvent::Output { pane: "%3".into(), bytes: b"ol\xc3\xa1\r\n".to_vec() },
        ControlEvent::Output { pane: "%3".into(), bytes: b"hi\x1b[31m!".to_vec() },
        ControlEvent::Paused("%3".into()),
        ControlEvent::Notice("layout-change".into()),
    ]);
}

#[cfg(unix)]
#[tokio::test]
async fn control_observer_streams_shadow_output_without_blocking_typing() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    let mut rx = pool.watch(request("state")).await.unwrap();
    let flags = server.run(&["list-clients", "-t", "=fixture", "-F", "#{client_flags}"]);
    assert!(flags.contains("ignore-size"), "{flags}");
    // Cliente read-only faz o tmux recusar o send-keys de quem digita na sessão ("client is read-only").
    assert!(!flags.contains("read-only"), "{flags}");
    assert!(!flags.contains("no-output"), "{flags}");
    // Seed inicial da tela-sombra.
    let initial = pool.capture(request("state")).await.unwrap();
    assert!(!initial.text.contains("typed-shadow"));
    let pane = initial.pane.expect("pane identity após seed inicial");
    let _ = rx.borrow_and_update();
    server.run(&["send-keys", "-t", "fixture", "-l", "--", "typed-shadow"]);
    server.run(&["send-keys", "-t", "fixture", "Enter"]);
    // Acorda por evento da tela-sombra e lê só por `peek_shadow` (zero `capture-pane`).
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some((text, _)) = pool
                .peek_shadow("fixture", &pane.id, pane.created, 80, false, false)
                .await
                && text.contains("typed-shadow")
            {
                break;
            }
            rx.changed().await.unwrap();
        }
    }).await.expect("tela-sombra deve refletir send-keys por evento %output");
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn steady_state_capture_reads_shadow_in_memory_without_tmux_commands() {
    let (_dir, program, _, log) = fake_observer("normal");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    pool.acquire(request("state")).await.unwrap();
    let first = pool.capture(request("state")).await.unwrap();
    assert_eq!(first.text, "ready\n\n\n\n");
    let after_seed = std::fs::read_to_string(&log).unwrap();
    for _ in 0..5 {
        let cached = pool.capture_shadow(request("state")).await.unwrap();
        assert_eq!(cached.text, "ready\n\n\n\n");
    }
    let after_shadow = std::fs::read_to_string(&log).unwrap();
    assert_eq!(after_shadow.len(), after_seed.len(), "capture_shadow em regime permanente envia zero comandos tmux");
    for _ in 0..3 {
        let verified = pool.capture(request("state")).await.unwrap();
        assert_eq!(verified.text, "ready\n\n\n\n");
    }
    let after_verified = std::fs::read_to_string(&log).unwrap();
    let delta = &after_verified[after_shadow.len()..];
    assert!(!delta.contains("capture-pane"), "capture verificado em regime permanente não chama capture-pane: {delta}");
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn output_queued_after_info_forces_reseed_before_next_delta() {
    let (_dir, program, _, log) = fake_observer("output-after-info");
    let pool = TerminalPool::with_program(program, None, Limits::default());
    pool.acquire(request("state")).await.unwrap();
    // 1.ª captura: `%output %3 drifted` chega no mesmo read logo após `HG_END` de `info()`.
    // Como a semeadura ficou suja, esta chamada cai na captura direta (2.º `capture-pane`) sem renderizar a sombra inconsistente.
    let first = pool.capture(request("state")).await.unwrap();
    assert_eq!(first.text, "drifted\n\n\n\n");
    let after_first = std::fs::read_to_string(&log).unwrap();
    assert_eq!(after_first.matches("capture-pane ").count(), 2);
    // 2.ª leitura via `capture_shadow`: a sombra continua marcada como suja, então re-semeia
    // com o cursor atualizado (7, 0) antes de aceitar deltas.
    let reseeded = pool.capture_shadow(request("state")).await.unwrap();
    assert_eq!(reseeded.text, "drifted\n\n\n\n");
    let after_reseed = std::fs::read_to_string(&log).unwrap();
    assert_eq!(after_reseed.matches("capture-pane ").count(), 3, "saída enfileirada após info() precisa forçar re-seed");
    // 3.ª leitura via `capture_shadow`: aplica o `%output %3 !` pós-reseed no cursor (7, 0) sem novo `capture-pane`.
    let with_delta = pool.capture_shadow(request("state")).await.unwrap();
    assert_eq!(with_delta.text, "drifted!\n\n\n\n");
    let after_delta = std::fs::read_to_string(&log).unwrap();
    assert_eq!(after_delta.len(), after_reseed.len(), "após re-seed limpo, delta entra em memória sem comandos tmux");
    pool.release("state").await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn respawn_pane_clear_history_and_alt_screen_scrollback_match_tmux() {
    let server = IsolatedTmux::new();
    let pool = server.pool();
    server.run(&["respawn-pane", "-k", "-t", "=fixture:", "python3 -u -c 'import sys,time; [print(f\"hist-{i}\") for i in range(40)]; print(\"MARK_READY\"); time.sleep(30)'"]);
    let r = request("state");
    let seeded = server.await_text(&pool, &r, "MARK_READY").await;
    assert!(seeded.contains("hist-0"), "{seeded}");

    // `clear-history` limpa o scrollback fora do PTY; `capture()` detecta queda em `#{history_size}` e re-semeia.
    server.run(&["clear-history", "-t", "=fixture:"]);
    let after_clear = pool.capture(r.clone()).await.unwrap().text;
    assert!(!after_clear.contains("hist-0"), "histórico apagado não pode reaparecer: {after_clear}");
    assert_eq!(after_clear, server.run(&["capture-pane", "-p", "-t", "=fixture:", "-S", "-200"]));

    // `respawn-pane` mantém o ID e a geometria mas troca o PID; `capture()` invalida a sombra pelo PID.
    // Semear primeiro com `lines: 0` (só viewport) numa tela alternativa com histórico e linha quebrada
    // deve usar `#{history_size}` para manter fallback quando `capture_shadow` pedir `lines: 200` depois.
    server.run(&["respawn-pane", "-k", "-t", "=fixture:", "python3 -u -c 'import sys,time; [print(f\"alt-hist-{i}\") for i in range(40)]; sys.stdout.write(\"\\x1b[?1049h\" + \"A\"*150 + \"ALT_BODY\"); sys.stdout.flush(); time.sleep(30)'"]);
    let mut viewport_only = r.clone();
    viewport_only.lines = 0;
    server.await_text(&pool, &viewport_only, "ALT_BODY").await;
    let after_respawn = pool.capture_shadow(r.clone()).await.unwrap().text;
    assert!(after_respawn.contains("alt-hist-0"), "scrollback acima da tela alternativa deve ser preservado mesmo após seed com lines=0: {after_respawn}");
    assert_eq!(after_respawn, server.run(&["capture-pane", "-p", "-t", "=fixture:", "-S", "-200"]));
    pool.release("state").await.unwrap();
}

/// tmux de verdade, sem TUI do Codex: o seletor nunca abre. Digita uma vez, tenta o segundo Enter só com
/// nada aberto e fecha com um Esc; outro pedido de tecla espera a trava da vida até o fim.
#[cfg(unix)]
#[tokio::test]
async fn codex_permission_selector_on_a_real_pane_that_never_opens_it() {
    use hangar_server::permission_control::{PermissionAction, codex};
    let server = IsolatedTmux::new();
    // O `cat` ecoa um composer vazio do Codex (`›`): sem ele o seletor recusa antes de digitar.
    server.run(&["send-keys", "-t", "fixture", "-l", "--", "›"]);
    let ids = server.run(&["display-message", "-p", "-t", "fixture", "#{pane_id}\t#{session_created}"]);
    let (pane, created) = ids.trim().split_once('\t').unwrap();
    let binding = hangar_server::terminal_input::TerminalBinding { name: "fixture".into(), pane: pane.into(), conversation: "thread".into(),
        generation: 1, created: created.parse().unwrap(), mux_argv: vec!["tmux".into(), "-u".into(), "-L".into(), server.label.clone()],
        windows: false, clipboard_lock_path: None };
    let serial = std::sync::Arc::new(tokio::sync::Mutex::new(()));
    let selector = std::sync::Arc::new(hangar_server::runtime::codex_terminal::pane_driver(&binding, serial.clone(), None));
    let keys = hangar_server::runtime::codex_terminal::pane_driver(&binding, serial, None);
    let read = { let d = selector.clone(); tokio::spawn(async move { codex(&d, PermissionAction::Read { probe: false }).await }) };
    tokio::time::sleep(Duration::from_millis(100)).await;
    let typed = keys.text("depois");
    let (read, typed) = tokio::join!(read, typed);
    assert_eq!(read.unwrap().unwrap_err().code, "permission_picker_not_opened");
    assert!(hangar_server::session_write::control::pane_step_answer(&typed).is_ok());
    let screen = server.run(&["capture-pane", "-p", "-t", "fixture"]);
    let (permissions, after) = (screen.find("/permissions").unwrap(), screen.rfind("depois").unwrap());
    assert!(permissions < after, "a tecla concorrente sai depois da sequência inteira: {screen}");
    // Outro nascimento com o mesmo nome: nada é digitado.
    let stale = hangar_server::terminal_input::TerminalBinding { created: 1, ..binding };
    let error = codex(&hangar_server::runtime::codex_terminal::pane_driver(&stale, Default::default(), None), PermissionAction::Read { probe: false }).await.unwrap_err();
    assert_eq!(error.code, "stale_mux");
    assert_eq!(server.run(&["capture-pane", "-p", "-t", "fixture"]), screen);
}

#[test]
fn stray_hook_output_outside_a_frame_is_ignored() {
    let mut parser = ControlParser::default();
    assert_eq!(parser.push(b"saida de um hook\n%begin 3 9 0\nlinha\n%end 3 9 0\n").unwrap(), vec![
        ControlEvent::Frame { identity: FrameIdentity { timestamp: 3, command: 9, flags: 0 }, text: "linha\n".into(), error: false },
    ]);
    assert!(ControlParser::default().push(b"%end 1 1 0\n").is_err());
}

#[test]
fn stray_hook_output_in_another_encoding_is_ignored_too() {
    let mut parser = ControlParser::default();
    assert!(parser.push(b"sa\xeddo do hook em latin-1\n%begin 4 9 0\nok\n%end 4 9 0\n").unwrap().len() == 1);
}

#[test]
fn notices_only_with_the_watch_parser() {
    let feed = b"%session-changed $0 t\n%client-session-changed /dev/pts/5 $0 t\n%layout-change @0 ca7d,100x29,0,0,0 ca7d,100x29,0,0,0 *\n%client-detached /dev/pts/5\n%window-add @1\n";
    assert!(ControlParser::default().push(feed).unwrap().is_empty(), "o observador da prévia não muda");
    let notices: Vec<ControlEvent> = ControlParser::with_notices().push(feed).unwrap();
    assert_eq!(notices, ["session-changed", "client-session-changed", "layout-change", "client-detached"]
        .map(|kind| ControlEvent::Notice(kind.into())).to_vec());
}

/// Só `%begin ` com espaço é marcador de quadro: um aviso que só começa com `%begin` segue ignorado nos dois
/// parsers, como era antes do vigia.
#[test]
fn a_notice_that_only_starts_with_begin_is_not_a_frame() {
    for mut parser in [ControlParser::default(), ControlParser::with_notices()] {
        assert_eq!(parser.push(b"%beginning-of-something x\n%begin 5 9 0\nok\n%end 5 9 0\n").unwrap(), vec![
            ControlEvent::Frame { identity: FrameIdentity { timestamp: 5, command: 9, flags: 0 }, text: "ok\n".into(), error: false },
        ]);
    }
}

/// No psmux o Hangar não liga cliente de controle: a contagem de terminais por `#{session_attached}` da
/// Task 9 depende disso.
#[cfg(windows)]
#[tokio::test]
async fn the_watch_refuses_on_windows() {
    let Err(error) = hangar_server::terminal_control::watch_notices(&["tmux".into()], "t") else { panic!("o vigia não pode subir no Windows") };
    assert_eq!(error.0, "terminal control unavailable");
}

#[cfg(unix)]
#[tokio::test]
async fn terminal_driver_reads_active_shadow_without_capture_pane_subprocess() {
    use hangar_server::terminal_input::{
        CommandOutput, CommandRequest, InputFacts, InputLimits, IoFuture, NativeMessage,
        PluginReply, PluginRequest, ProcessIo, ServiceError, ServiceFuture, TerminalBinding,
        TerminalDriver, TerminalIo, TerminalServices, WriteOutcome,
    };
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    struct CountingIo {
        inner: ProcessIo,
        captures: AtomicUsize,
    }
    impl TerminalIo for CountingIo {
        fn command<'a>(&'a self, request: CommandRequest) -> IoFuture<'a, CommandOutput> {
            if request.args.iter().any(|arg| arg == "capture-pane") {
                self.captures.fetch_add(1, Ordering::SeqCst);
            }
            self.inner.command(request)
        }
        fn socket<'a>(&'a self, d: &'a NativeMessage, env: Vec<u8>) -> IoFuture<'a, WriteOutcome> {
            self.inner.socket(d, env)
        }
    }
    struct NoopServices;
    impl TerminalServices for NoopServices {
        fn facts<'a>(&'a self, _: &'a TerminalBinding) -> ServiceFuture<'a, InputFacts> {
            Box::pin(async { Err(ServiceError("unused")) })
        }
        fn publish<'a>(&'a self, _: &'a TerminalBinding, _: PluginRequest) -> ServiceFuture<'a, PluginReply> {
            Box::pin(async { Err(ServiceError("unused")) })
        }
        fn permission_guard<'a>(&'a self, _: &'a TerminalBinding) -> ServiceFuture<'a, ()> {
            Box::pin(async { Ok(()) })
        }
    }

    let tmux = IsolatedTmux::new();
    let session = "fixture".to_owned();
    let pane = tmux.run(&["display-message", "-p", "-t", "=fixture:", "#{pane_id}"]).trim().to_owned();
    let created: u64 = tmux.run(&["display-message", "-p", "-t", &pane, "#{session_created}"]).trim().parse().unwrap();
    let pool = tmux.pool();

    // Sem observador ativo, `peek_shadow` devolve None.
    assert!(pool.peek_shadow(&session, &pane, created, 200, false, false).await.is_none());

    // Observador ativo semeia a tela-sombra.
    let mut req = request("mon");
    req.target = pane.clone();
    pool.capture(req.clone()).await.unwrap();
    // Pane ou vida divergente nunca recebe o quadro de outro pane/sessão.
    assert!(pool.peek_shadow(&session, "%99999", created, 200, false, false).await.is_none());
    assert!(pool.peek_shadow(&session, &pane, created + 1, 200, false, false).await.is_none());
    assert!(pool.peek_shadow(&session, "=fixture:9.9", created, 200, false, false).await.is_none());
    // `matches_mux` é fail-closed para `-L`, `-S` divergente e flags desconhecidas.
    assert!(pool.matches_mux(&["tmux".into(), "-S".into(), tmux.socket.to_string_lossy().into_owned()]));
    assert!(pool.matches_mux(&["tmux".into(), "-u".into(), format!("-S{}", tmux.socket.display())]));
    assert!(!pool.matches_mux(&["tmux".into(), "-Lother".into()]));
    assert!(!pool.matches_mux(&["tmux".into(), "-S/tmp/other.sock".into()]));
    assert!(!pool.matches_mux(&["tmux".into(), "-uS".into(), tmux.socket.to_string_lossy().into_owned()]));

    // Nova saída entra por `%output` direto na sombra.
    let mut rx = pool.subscribe_by_session(&session, &pane).await.expect("canal ativo");
    let _ = rx.borrow_and_update();
    tmux.run(&["send-keys", "-t", &pane, "-l", "DRIVER_SHADOW_MARKER"]);
    tmux.run(&["send-keys", "-t", &pane, "Enter"]);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some((text, _)) = pool.peek_shadow(&session, &pane, created, 200, false, false).await
                && text.contains("DRIVER_SHADOW_MARKER")
            {
                break;
            }
            let _ = rx.changed().await;
        }
    }).await.expect("tela-sombra recebeu o marcador via %output");

    let binding = TerminalBinding {
        name: session.clone(),
        pane: pane.clone(),
        conversation: "conv-1".into(),
        generation: 1,
        created,
        mux_argv: vec!["tmux".into(), "-S".into(), tmux.socket.to_string_lossy().into_owned()],
        windows: false,
        clipboard_lock_path: None,
    };
    let io = Arc::new(CountingIo { inner: ProcessIo::default(), captures: AtomicUsize::new(0) });
    let driver = TerminalDriver::new(binding, Arc::new(NoopServices), io.clone(), InputLimits::default())
        .controls()
        .with_pool(pool.clone());

    let screen = driver.capture().await.expect("capture via tela-sombra");
    assert!(screen.contains("DRIVER_SHADOW_MARKER"), "tela lida não trouxe o marcador: {screen:?}");
    let _ = driver.composer_empty().await;
    assert_eq!(io.captures.load(Ordering::SeqCst), 0, "TerminalDriver não deve abrir subprocesso capture-pane com tela-sombra ativa");

    pool.release("mon").await.unwrap();
}
