//! Fixtures do lançador e das integrações do servidor.
use std::sync::Mutex;
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_session_open_policy::AgentProvider;
use serde_json::Value;

use crate::{Mux, MuxOutput, NOT_INHERITED, PaneSpec, SERVER_SECRETS, TerminalEnv};

/// Multiplexador falso: responde na ordem as saídas dadas, cada uma depois de `delay`, e guarda cada argv.
#[derive(Default)]
pub struct FakeMux { pub scope: Vec<String>, pub replies: Mutex<Vec<MuxOutput>>, pub seen: Mutex<Vec<Vec<String>>>, pub delay: Duration,
    pub notes: Mutex<Vec<Value>> }

impl FakeMux {
    pub fn answering(replies: Vec<MuxOutput>) -> Self { Self { replies: Mutex::new(replies), ..Default::default() } }
    pub fn runs(&self) -> Vec<Vec<String>> { self.seen.lock().unwrap().clone() }
    /// Só os `new-session`: a prova de vida acrescenta consultas.
    pub fn creations(&self) -> Vec<Vec<String>> { self.runs().into_iter().filter(|run| run.iter().any(|a| a == "new-session")).collect() }
}

impl Mux for FakeMux {
    fn scope(&self) -> BoxFuture<'_, Vec<String>> { Box::pin(async { self.scope.clone() }) }
    fn run(&self, argv: Vec<String>) -> BoxFuture<'_, MuxOutput> {
        let reply = {
            let mut seen = self.seen.lock().unwrap();
            let mut replies = self.replies.lock().unwrap();
            seen.push(argv);
            if replies.is_empty() { ok() } else { replies.remove(0) }
        };
        let delay = self.delay;
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            reply
        })
    }
    fn diary(&self, line: Value) { self.notes.lock().unwrap().push(line); }
}

pub fn ok() -> MuxOutput { MuxOutput { code: Some(0), ..Default::default() } }
pub fn failed(stderr: &str) -> MuxOutput { MuxOutput { code: Some(1), stdout: String::new(), stderr: stderr.into() } }

pub fn machine_at(default_config_dir: &str) -> TerminalEnv { TerminalEnv { default_config_dir: default_config_dir.into(), ..machine() } }

pub fn machine() -> TerminalEnv {
    TerminalEnv { windows: false, program: "tmux".into(), display: vec![("WAYLAND_DISPLAY".into(), "wayland-1".into())], server_config_dir: None,
        default_config_dir: "/r/home/.claude".into(), birth: Duration::from_millis(500) }
}

pub fn claude(env: Vec<(String, String)>, config_dir: Option<&str>) -> PaneSpec {
    PaneSpec { name: "s1".into(), cwd: "/r/work/proj".into(), provider: AgentProvider::Claude, key: "k".repeat(32), env,
        config_dir: config_dir.map(str::to_owned),
        command: ["claude", "--session-id", "11111111-1111-4111-8111-111111111111", "--plugin-dir", "/repo/plugins/hangar", "--plugin-dir",
            "/repo/plugins/github-actions", "--permission-mode", "bypassPermissions"].map(str::to_owned).into() }
}

/// O comando sem o `env -u` das variáveis não herdadas, como o Python o montava.
pub fn undo_not_inherited(command: &str) -> String {
    let words: Vec<&str> = command.split(' ').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if words[i] == "-u" && words.get(i + 1).is_some_and(|var| NOT_INHERITED.contains(var) || SERVER_SECRETS.contains(var)) {
            i += 2;
            continue;
        }
        out.push(words[i]);
        i += 1;
    }
    let out = out.join(" ");
    out.strip_prefix("exec env ").filter(|rest| !rest.starts_with("-u ")).map_or(out.clone(), |rest| format!("exec {rest}"))
}
