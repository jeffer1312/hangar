use hangar_server::runtime::gateway::RuntimeRegistry;
use std::{io::Write, sync::{Arc, Mutex}};

#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);
impl Write for Buffer {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

/// Um teste só neste binário: o assinante de log é global.
#[tokio::test]
async fn refusals_leave_their_reason_in_the_log() {
    if crate::run_in_isolated_process(module_path!(), "refusals_leave_their_reason_in_the_log", "HANGAR_ISOLATED_RUNTIME_DIAGNOSTICS") {
        return;
    }
    let output = Arc::new(Mutex::new(Vec::new()));
    let capture = output.clone();
    let subscriber = tracing_subscriber::fmt().without_time().with_ansi(false)
        .with_writer(move || Buffer(capture.clone())).finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // Vigia do Codex com terminal sem multiplexador: a rodada sai sem decidir, mas diz por quê.
    let home = tempfile::tempdir().unwrap();
    let missing = home.path().join("missing-mux");
    let watcher = hangar_server::runtime::codex_terminal::Watcher::new(hangar_server::runtime::codex_terminal::WatchConfig {
        home: home.path().into(), queue_dir: home.path().join("queue"),
        mux: hangar_server::list::mux::Mux::with_program(&missing, std::time::Duration::from_secs(5)), mux_program: missing.clone().into_os_string() });
    let watched = Arc::new(RuntimeRegistry::new("instance-test".into()));
    // Sem sessão para adotar a rodada nem abre o multiplexador: não há o que avisar.
    watcher.round(&watched).await;
    let idle = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    assert!(!idle.contains("codex_watch_panes_unavailable"), "sem nada a decidir a vigia abriu o multiplexador: {idle}");
    // O sidecar dá a ela o que decidir.
    let sidecars = hangar_server::runtime::codex_sidecar::dir(home.path());
    std::fs::create_dir_all(&sidecars).unwrap();
    std::fs::write(sidecars.join("watched.json"),
        serde_json::json!({"name":"watched","endpoint":"ws://127.0.0.1:9","thread_id":"thread-test","app_pid":1}).to_string()).unwrap();
    watcher.round(&watched).await;

    let log = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    let count = |needle: &[&str]| log.lines().filter(|line| needle.iter().all(|n| line.contains(n))).count();
    assert_eq!(count(&["vigia do Codex com terminal sem a lista de panes", "codex_watch_panes_unavailable"]), 1, "{log}");
}
