//! O que se pergunta ao multiplexador e aos sidecars para saber se a sessão vive; sem convites.
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use crate::state::capture::MuxProcess;
use crate::state::parked::{codex_sidecar_path, sidecar_path};

const MUX_TIMEOUT: Duration = Duration::from_secs(5);

/// O que se pergunta ao multiplexador e aos sidecars; os testes trocam por um falso.
pub trait LifeProbe: Send + Sync {
    /// Nascimento do terminal; `None` também quando o multiplexador não respondeu.
    fn birth<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<u64>>;
    /// `None` = o multiplexador não respondeu, que não é sessão morta.
    fn has_session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<bool>>;
    /// Chave do sidecar sem terminal ou Codex, nessa ordem, e se uma transferência o escreveu
    /// (`transfer_id`).
    fn sidecar(&self, name: &str) -> Option<(String, bool)>;
    fn sidecar_exists(&self, name: &str) -> bool;
}

pub struct MuxProbe { program: OsString, home: PathBuf, mux: MuxProcess }

impl MuxProbe {
    /// `home`: o `Path.home()` do Python, base de `~/.hangar/<sidecars>`.
    pub fn new(program: impl Into<OsString>, home: PathBuf) -> Self {
        let program = program.into();
        Self { mux: MuxProcess::new(program.clone(), MUX_TIMEOUT), program, home }
    }

    fn sidecar_paths(&self, name: &str) -> [PathBuf; 4] {
        [
            sidecar_path(name, &self.home),
            codex_sidecar_path(name, &self.home),
            crate::runtime::codex_sidecar::path(&crate::runtime::antigravity_sidecar::dir(&self.home), name),
            crate::runtime::codex_sidecar::path(&crate::runtime::opencode_sidecar::dir(&self.home), name),
        ]
    }
}

fn text(meta: &Value, field: &str) -> Option<String> {
    meta.get(field).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned)
}

impl LifeProbe for MuxProbe {
    fn birth<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<u64>> {
        Box::pin(async move {
            let mut command = crate::terminal_input::child_command(&self.program);
            // `-t =nome` sem os dois pontos imprime linha vazia com rc 0 no tmux 3.x.
            command.args(["display-message", "-p", "-t", &format!("={name}:"), "#{session_created}"])
                .stdin(std::process::Stdio::null()).kill_on_drop(true);
            let out = tokio::time::timeout(MUX_TIMEOUT, command.output()).await.ok()?.ok()?;
            if !out.status.success() {
                return None;
            }
            let secs: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
            let birth = (secs.is_finite() && secs > 0.0).then_some(secs as u64)?;
            let dir = self.home.join(".hangar");
            // O nome pode ter mudado e outro pane pode ter nascido no mesmo segundo.
            if dir.join("memory").is_dir() {
                let mux = crate::list::mux::Mux::with_program(self.program.clone(), MUX_TIMEOUT);
                if let Some(key) = mux.session_env(name, "CP_SESSION_KEY").await.filter(|key| !key.is_empty()) {
                    let owned = name.to_owned();
                    tokio::task::spawn_blocking(move || {
                        hangar_memory::privacy::bind(&dir, hangar_memory::privacy::Identity {
                            name: &owned, life: &format!("t:{birth}"), key: Some(&key), sid: None,
                        })
                    }).await.ok()?.ok()?;
                }
            }
            Some(birth)
        })
    }
    fn has_session<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<bool>> {
        Box::pin(self.mux.has_session(name))
    }
    /// O primeiro sidecar com chave, como o laço de `share_life.session_life`.
    fn sidecar(&self, name: &str) -> Option<(String, bool)> {
        self.sidecar_paths(name).iter().find_map(|path| {
            let meta: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            Some((text(&meta, "key")?, text(&meta, "transfer_id").is_some()))
        })
    }
    fn sidecar_exists(&self, name: &str) -> bool {
        self.sidecar_paths(name).iter().any(|p| p.exists())
    }
}
