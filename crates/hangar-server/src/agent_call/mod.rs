//! A ligação do número de agente pelo `agy` (voz do Gemini): a identidade limitada do MCP dela e o `agy` numa pasta
//! própria (`~/.hangar/agent-call`), sem terminal, sem arquivos e só com o MCP da ligação. Uma ligação por vez: o
//! `start` gera o token dela, que vale até o `stop`, e o servidor o confere em `/mcp/call/` (`mcp`). Quem liga ao
//! ciclo da ligação e ao `VoiceEngine` é o motor do Gemini.
mod mcp;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hangar_antigravity::call::{CallTmux, McpCommand};
use hangar_mcp_stdio::call::{Credential, Mode};
use hangar_zap::CallMode;
use subtle::ConstantTimeEq;

use crate::routes::AppState;

pub use mcp::router;

/// A pasta da ligação, dentro de `~/.hangar`: o agente e o arquivo do token.
const FOLDER: &str = "agent-call";
const CREDENTIAL: &str = "mcp-call.json";

/// O que abre o `agy` de uma ligação.
#[derive(Clone, Debug)]
pub struct CallStart {
    pub mode: CallMode,
    /// O token da rodada do Assistente que a ligação com o dono lê e onde nascem os cartões; ignorado no recado.
    pub round_token: Option<String>,
    /// O `ANTIGRAVITY_MIC` (`hangar_agy_mic::AgyMic::env_value`).
    pub mic: String,
    /// O contexto da conversa, que vai ao corpo do agente antes da lista das ferramentas.
    pub instructions: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CallError {
    /// Já há uma ligação no `agy`.
    Busy,
    /// Sem o `agy` nesta máquina.
    NoAgy,
    /// A pasta, o arquivo ou o tmux da ligação falharam.
    Io(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("agent_call_busy: já há uma ligação no agy"),
            Self::NoAgy => f.write_str("agent_call_no_agy: o agy não está instalado nesta máquina"),
            Self::Io(reason) => write!(f, "agent_call_failed: {reason}"),
        }
    }
}

/// O que o token da ligação alcança, como o `/mcp/call/` o vê.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallGrant {
    pub mode: Mode,
    /// O token da rodada para onde a ligação com o dono segue; `None` no recado.
    pub round: Option<String>,
}

struct Grant {
    token: String,
    access: CallGrant,
}

/// As ligações do `agy` deste servidor: no máximo uma.
pub struct AgentCalls {
    grant: Mutex<Option<Grant>>,
    /// Preso do começo ao fim do `start` e do `stop`: a segunda ligação espera a vez e então vê a primeira.
    live: tokio::sync::Mutex<bool>,
    tmux: CallTmux,
}

impl Default for AgentCalls {
    fn default() -> Self {
        Self { grant: Mutex::new(None), live: tokio::sync::Mutex::new(false), tmux: CallTmux::default() }
    }
}

/// O que o `start` grava antes de abrir o tmux.
struct Prepared {
    dir: PathBuf,
    token: String,
    command: Vec<String>,
}

impl AgentCalls {
    /// Abre o `agy` da ligação. O token nasce aqui e vale até o `stop`.
    ///
    /// # Errors
    ///
    /// `Busy` com outra ligação aberta, `NoAgy` sem o programa, `Io` quando a pasta ou o tmux falham (nada fica
    /// aberto).
    pub async fn start(&self, st: &AppState, call: CallStart) -> Result<(), CallError> {
        let mut live = self.live.lock().await;
        if *live {
            return Err(CallError::Busy);
        }
        let agy = crate::cli_probe::resolve_program("agy", &st.accounts.env).ok_or(CallError::NoAgy)?;
        let server = std::env::current_exe().map_err(|error| CallError::Io(format!("o hangar-server não se achou: {error}")))?;
        let env = st.accounts.env.base.clone();
        let inherited = move |name: &str| env.get(name).cloned();
        let prepared = prepare(&st.hangar_dir, st.cfg.listen.port(), &server, &agy, &inherited, &call).map_err(|error| {
            self.revoke(&st.hangar_dir.join(FOLDER));
            CallError::Io(error.to_string())
        })?;
        let round = (call.mode == CallMode::Owner).then_some(call.round_token).flatten();
        *self.grants() = Some(Grant { token: prepared.token, access: CallGrant { mode: mode(call.mode), round } });
        let tmux = self.tmux.clone();
        let dir = prepared.dir.clone();
        let opened = tokio::task::spawn_blocking(move || tmux.start(&dir, &prepared.command)).await;
        match opened {
            Ok(Ok(())) => {
                *live = true;
                Ok(())
            }
            Ok(Err(error)) => {
                self.revoke(&prepared.dir);
                Err(CallError::Io(error.to_string()))
            }
            Err(error) => {
                self.revoke(&prepared.dir);
                Err(CallError::Io(error.to_string()))
            }
        }
    }

    /// Fecha a ligação: o token cai antes do `agy`, para a chamada em curso não terminar depois do fim.
    pub async fn stop(&self, st: &AppState) {
        let mut live = self.live.lock().await;
        self.revoke(&st.hangar_dir.join(FOLDER));
        let tmux = self.tmux.clone();
        match tokio::task::spawn_blocking(move || tmux.stop()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(code = "agent_call_stop_failed", %error, "o tmux da ligação não fechou"),
            Err(error) => tracing::warn!(code = "agent_call_stop_failed", %error, "o tmux da ligação não fechou"),
        }
        *live = false;
    }

    /// Digita `text` e Enter no `agy` da ligação (o `/voice live`, por exemplo).
    ///
    /// # Errors
    ///
    /// Sem ligação aberta ou com o tmux fora.
    pub async fn send_line(&self, text: &str) -> Result<(), CallError> {
        let live = self.live.lock().await;
        if !*live {
            return Err(CallError::Io("sem ligação aberta".into()));
        }
        let (tmux, text) = (self.tmux.clone(), text.to_owned());
        let sent = tokio::task::spawn_blocking(move || tmux.send_line(&text)).await;
        drop(live);
        match sent {
            Ok(result) => result.map_err(|error| CallError::Io(error.to_string())),
            Err(error) => Err(CallError::Io(error.to_string())),
        }
    }

    /// O alcance do token, se for o da ligação aberta.
    pub(crate) fn grant_for(&self, token: &[u8]) -> Option<CallGrant> {
        let grant = self.grants();
        let grant = grant.as_ref()?;
        (!token.is_empty() && bool::from(grant.token.as_bytes().ct_eq(token))).then(|| grant.access.clone())
    }

    fn revoke(&self, dir: &Path) {
        *self.grants() = None;
        match std::fs::remove_file(dir.join(CREDENTIAL)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(code = "agent_call_credential_left", %error, "o arquivo do token da ligação ficou");
            }
            _ => {}
        }
    }

    fn grants(&self) -> MutexGuard<'_, Option<Grant>> {
        self.grant.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn mode(mode: CallMode) -> Mode {
    match mode {
        CallMode::Owner => Mode::Owner,
        CallMode::Message => Mode::Message,
    }
}

/// A pasta da ligação com o agente e o arquivo do token novo, e o comando do pane.
fn prepare(hangar_dir: &Path, port: u16, server: &Path, agy: &Path, inherited: &dyn Fn(&str) -> Option<String>, call: &CallStart)
    -> std::io::Result<Prepared> {
    let dir = hangar_dir.join(FOLDER);
    std::fs::create_dir_all(&dir)?;
    let token = hangar_core::ids::random_hex(32);
    let credential = dir.join(CREDENTIAL);
    Credential { url: format!("http://127.0.0.1:{port}{}", mcp::PATH), token: token.clone() }.write(&credential)?;
    let mcp = McpCommand { program: server.to_owned(),
        args: vec!["mcp-stdio".into(), "--call".into(), credential.to_string_lossy().into_owned()] };
    let agent = hangar_antigravity::call::agent_path(&dir);
    if let Some(parent) = agent.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tools = hangar_mcp_stdio::call::tools(mode(call.mode));
    hangar_core::fs::atomic_write(&agent, hangar_antigravity::call::agent_markdown(&mcp, &call.instructions, tools).as_bytes())?;
    let command = hangar_antigravity::call::pane_command(agy, inherited, &call.mic);
    Ok(Prepared { dir, token, command })
}

#[cfg(test)]
mod tests;
