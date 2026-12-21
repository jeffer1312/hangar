//! A ligação do número de agente: a identidade limitada do MCP dela e, na voz do Gemini, o `agy` numa pasta própria
//! (`~/.hangar/agent-call`), sem terminal, sem arquivos e só com o MCP da ligação. Uma ligação por vez: o `start` (Gemini)
//! ou o `grant_line` (Codex, sem `agy`) gera o token dela, que vale até o `stop` ou o `release_line`, e o servidor o
//! confere em `/mcp/call/` (`mcp`). Quem liga ao ciclo da ligação e ao `VoiceEngine` são os motores de voz.
mod mcp;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hangar_antigravity::call::{CallTmux, McpCommand, Pane, agent_path};
use hangar_mcp_stdio::call::{Credential, Mode};
use hangar_zap::CallMode;
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use crate::routes::AppState;

pub use mcp::router;

/// A pasta da ligação, dentro de `~/.hangar`.
const FOLDER: &str = "agent-call";
/// A pasta de trabalho do `agy`, com o agente: o token fica fora dela.
const WORKSPACE: &str = "workspace";
/// A pasta só do dono (0700) com o arquivo do token.
const SECRET: &str = "credential";
const CREDENTIAL: &str = "mcp-call.json";
/// Quanto o `agy` tem para subir e abrir o MCP da ligação.
const READY_TIMEOUT: Duration = Duration::from_secs(60);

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
    /// O pane começa por `env -i`, que o psmux do Windows não tem.
    Unsupported,
    /// O `agy` não abriu o MCP da ligação no prazo.
    NotReady,
    /// A pasta, o arquivo ou o tmux da ligação falharam.
    Io(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("agent_call_busy: já há uma ligação no agy"),
            Self::NoAgy => f.write_str("agent_call_no_agy: o agy não está instalado nesta máquina"),
            Self::Unsupported => f.write_str("agent_call_unsupported: o agy da ligação ainda não roda no Windows"),
            Self::NotReady => f.write_str("agent_call_not_ready: o agy não abriu o MCP da ligação no prazo"),
            Self::Io(reason) => write!(f, "agent_call_failed: {reason}"),
        }
    }
}

/// O que o token da ligação alcança, como o `/mcp/call/` o vê.
#[derive(Clone, Debug)]
pub(crate) struct CallGrant {
    pub mode: Mode,
    /// O token da rodada para onde a ligação com o dono segue; `None` no recado.
    pub round: Option<String>,
    /// Fecha no fim da ligação: o pedido em voo para de encaminhar.
    pub ended: watch::Receiver<()>,
    ready: Arc<watch::Sender<bool>>,
}

impl CallGrant {
    /// O `agy` abriu o MCP da ligação: o `start` que espera por isso termina.
    pub fn mark_ready(&self) {
        self.ready.send_replace(true);
    }
}

struct Grant {
    token: String,
    access: CallGrant,
    /// Solto com a permissão (`revoke`), fecha o `ended` de cada pedido em voo.
    _end: watch::Sender<()>,
}

impl Grant {
    /// A permissão e o aviso de que o `agy` abriu o MCP dela.
    fn new(token: String, mode: Mode, round: Option<String>) -> (Self, watch::Receiver<bool>) {
        let (end, ended) = watch::channel(());
        let (ready, opened) = watch::channel(false);
        (Self { token, access: CallGrant { mode, round, ended, ready: Arc::new(ready) }, _end: end }, opened)
    }
}

/// A ligação aberta: o tmux dela e o processo do pane, para o `stop` alcançar o `agy`.
struct Live {
    tmux: CallTmux,
    pane: Option<Pane>,
}

/// As ligações do `agy` deste servidor: no máximo uma.
pub struct AgentCalls {
    grant: Mutex<Option<Grant>>,
    /// Preso do começo ao fim do `start` e do `stop`: a segunda ligação espera a vez e então vê a primeira.
    live: tokio::sync::Mutex<Option<Live>>,
    tmux: CallTmux,
    ready_timeout: Duration,
}

impl Default for AgentCalls {
    fn default() -> Self {
        Self { grant: Mutex::new(None), live: tokio::sync::Mutex::new(None), tmux: CallTmux::default(), ready_timeout: READY_TIMEOUT }
    }
}

/// O que o `start` grava antes de abrir o tmux.
struct Prepared {
    root: PathBuf,
    workspace: PathBuf,
    token: String,
    command: Vec<String>,
}

impl AgentCalls {
    /// Abre o `agy` da ligação e espera ele chegar ao MCP dela. O token nasce aqui e vale até o `stop`.
    ///
    /// # Errors
    ///
    /// `Unsupported` no Windows, `Busy` com outra ligação aberta, `NoAgy` sem o programa, `NotReady` quando o `agy` não
    /// abre o MCP no prazo e `Io` quando a pasta ou o tmux falham. Em todos nada fica aberto, nem com o `start`
    /// descartado no meio.
    pub async fn start(&self, st: &AppState, call: CallStart) -> Result<(), CallError> {
        if cfg!(windows) {
            return Err(CallError::Unsupported);
        }
        let mut live = self.live.lock().await;
        if live.is_some() {
            return Err(CallError::Busy);
        }
        let agy = crate::cli_probe::resolve_program("agy", &st.accounts.env).ok_or(CallError::NoAgy)?;
        let server = std::env::current_exe().map_err(|error| CallError::Io(format!("o hangar-server não se achou: {error}")))?;
        let port = st.cfg.listen.port();
        let prepared = {
            let env = &st.accounts.env.base;
            prepare(&st.hangar_dir, port, &server, &agy, &|name: &str| env.get(name).cloned(), &call)
        };
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.revoke(&st.hangar_dir.join(FOLDER));
                return Err(CallError::Io(error.to_string()));
            }
        };
        // Sem ela o agy para no "Do you trust the contents of this project?" e nunca abre o MCP. Só a pasta da ligação
        // entra na lista da conta padrão; o resto do arquivo é do dono.
        let settings = hangar_antigravity::Account::default().settings_path(&st.accounts.env.home);
        if let Err(error) = hangar_antigravity::settings::trust_workspace(&settings, &prepared.workspace) {
            self.revoke(&prepared.root);
            return Err(CallError::Io(format!("a pasta da ligação não ficou confiável no agy ({error})")));
        }
        *live = Some(self.launch(prepared, call.mode, call.round_token, self.tmux_for(port)).await?);
        Ok(())
    }

    /// Dá o token, abre o tmux e espera o `initialize` do `agy` no `/mcp/call/`: o tmux de pé não quer dizer que o
    /// `agy` subiu.
    async fn launch(&self, prepared: Prepared, mode: CallMode, round_token: Option<String>, tmux: CallTmux) -> Result<Live, CallError> {
        let round = (mode == CallMode::Owner).then_some(round_token).flatten();
        let (grant, mut opened) = Grant::new(prepared.token, grant_mode(mode), round);
        *self.grants() = Some(grant);
        let pending = Pending { calls: self, root: prepared.root, tmux: tmux.clone(), opening: Arc::default(), armed: true };
        let pane = match pending.open(prepared.workspace, prepared.command).await {
            Ok(pane) => pane,
            Err(error) => {
                pending.abandon().await;
                return Err(error);
            }
        };
        let ready = tokio::time::timeout(self.ready_timeout, opened.wait_for(|ready| *ready)).await.is_ok_and(|waited| waited.is_ok());
        if !ready {
            pending.abandon().await;
            return Err(CallError::NotReady);
        }
        pending.keep();
        Ok(Live { tmux, pane })
    }

    /// Fecha a ligação. O token cai antes do `agy`: pedido novo é recusado e o que estava em voo para de encaminhar
    /// (`CallGrant::ended`); a ferramenta que o Assistente já rodava termina lá dentro, sem o `owner_request`.
    pub async fn stop(&self, st: &AppState) {
        let mut live = self.live.lock().await;
        self.revoke(&st.hangar_dir.join(FOLDER));
        let (tmux, pane) = match live.take() {
            Some(Live { tmux, pane }) => (tmux, pane),
            None => (self.tmux_for(st.cfg.listen.port()), None),
        };
        match tokio::task::spawn_blocking(move || tmux.stop(pane.as_ref())).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(code = "agent_call_stop_failed", %error, "o tmux da ligação não fechou"),
            Err(error) => tracing::warn!(code = "agent_call_stop_failed", %error, "o tmux da ligação não fechou"),
        }
    }

    /// A identidade da ligação sem o `agy` (a voz do Codex): o mesmo token, o mesmo `/mcp/call/` e a mesma ponte
    /// `hangar-server mcp-stdio --call`, que o motor sobe. Vale até o `release_line`.
    ///
    /// # Errors
    ///
    /// `Busy` com o `agy` de uma ligação aberto e `Io` quando o arquivo do token não grava; nesse caso nada fica valendo.
    pub async fn grant_line(&self, st: &AppState, mode: CallMode, round_token: Option<String>) -> Result<McpCommand, CallError> {
        let live = self.live.lock().await;
        if live.is_some() {
            return Err(CallError::Busy);
        }
        let root = st.hangar_dir.join(FOLDER);
        let issued = std::env::current_exe().and_then(|server| issue(&root, st.cfg.listen.port(), &server));
        let (token, mcp) = match issued {
            Ok(issued) => issued,
            Err(error) => {
                self.revoke(&root);
                return Err(CallError::Io(format!("o token da ligação não gravou: {error}")));
            }
        };
        let round = (mode == CallMode::Owner).then_some(round_token).flatten();
        *self.grants() = Some(Grant::new(token, grant_mode(mode), round).0);
        Ok(mcp)
    }

    /// Fecha a identidade do `grant_line`. Com o `agy` de uma ligação aberto, a identidade é dele e fica.
    pub async fn release_line(&self, st: &AppState) {
        let live = self.live.lock().await;
        if live.is_none() {
            self.revoke(&st.hangar_dir.join(FOLDER));
        }
    }

    /// Digita `text` e Enter no `agy` da ligação (o `/voice live`, por exemplo).
    ///
    /// # Errors
    ///
    /// Sem ligação aberta ou com o tmux fora.
    pub async fn send_line(&self, text: &str) -> Result<(), CallError> {
        let live = self.live.lock().await;
        let Some(call) = live.as_ref() else {
            return Err(CallError::Io("sem ligação aberta".into()));
        };
        let (tmux, text) = (call.tmux.clone(), text.to_owned());
        drop(live);
        match tokio::task::spawn_blocking(move || tmux.send_line(&text)).await {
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

    /// O tmux da ligação deste servidor: com a porta no soquete, dois servidores da mesma pessoa não fecham a
    /// ligação um do outro.
    fn tmux_for(&self, port: u16) -> CallTmux {
        CallTmux { socket: format!("{}-{port}", self.tmux.socket), ..self.tmux.clone() }
    }

    /// A permissão cai, e com ela o token e o agente, que leva o contexto da conversa.
    fn revoke(&self, root: &Path) {
        *self.grants() = None;
        for file in [credential_path(root), agent_path(&root.join(WORKSPACE))] {
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(code = "agent_call_file_left", %error, "um arquivo da ligação ficou");
                }
                _ => {}
            }
        }
    }

    fn grants(&self) -> MutexGuard<'_, Option<Grant>> {
        lock(&self.grant)
    }
}

/// A abertura do tmux em curso. A trava do pane é a mesma da desistência: o fechamento dela vem sempre depois da
/// abertura, ou a abertura não acontece.
#[derive(Default)]
struct Opening {
    given_up: AtomicBool,
    pane: Mutex<Option<Pane>>,
}

/// O `start` entre dar o token e o `agy` responder. Descartado antes disso (o chamador desistiu), revoga o token e
/// fecha o que abriu.
struct Pending<'a> {
    calls: &'a AgentCalls,
    root: PathBuf,
    tmux: CallTmux,
    opening: Arc<Opening>,
    armed: bool,
}

impl Pending<'_> {
    async fn open(&self, dir: PathBuf, command: Vec<String>) -> Result<Option<Pane>, CallError> {
        let (tmux, opening) = (self.tmux.clone(), self.opening.clone());
        let opened = tokio::task::spawn_blocking(move || {
            let mut pane = lock(&opening.pane);
            if opening.given_up.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("a ligação acabou antes de o agy abrir"));
            }
            *pane = tmux.start(&dir, &command)?;
            Ok(*pane)
        }).await;
        match opened {
            Ok(result) => result.map_err(|error| CallError::Io(error.to_string())),
            Err(error) => Err(CallError::Io(error.to_string())),
        }
    }

    /// O `start` terminou: o que ele abriu fica com a ligação.
    fn keep(mut self) {
        self.armed = false;
    }

    /// O `start` falhou: o token cai e o tmux fecha antes de o erro voltar.
    async fn abandon(mut self) {
        self.armed = false;
        self.calls.revoke(&self.root);
        self.opening.given_up.store(true, Ordering::SeqCst);
        let (tmux, opening) = (self.tmux.clone(), self.opening.clone());
        if let Err(error) = tokio::task::spawn_blocking(move || close(&tmux, &opening)).await {
            tracing::warn!(code = "agent_call_stop_failed", %error, "o tmux da ligação não fechou");
        }
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.calls.revoke(&self.root);
        self.opening.given_up.store(true, Ordering::SeqCst);
        let (tmux, opening) = (self.tmux.clone(), self.opening.clone());
        // O drop não espera: o fechamento segue numa thread.
        std::thread::spawn(move || close(&tmux, &opening));
    }
}

fn close(tmux: &CallTmux, opening: &Opening) {
    let pane = lock(&opening.pane);
    if let Err(error) = tmux.stop(pane.as_ref()) {
        tracing::warn!(code = "agent_call_stop_failed", %error, "o tmux da ligação não fechou");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn grant_mode(mode: CallMode) -> Mode {
    match mode {
        CallMode::Owner => Mode::Owner,
        CallMode::Message => Mode::Message,
    }
}

fn credential_path(root: &Path) -> PathBuf {
    root.join(SECRET).join(CREDENTIAL)
}

/// A pasta onde o `agy` da ligação roda: a conversa dele é a digitada nela (`paths::conversation_in_workspace`).
pub(crate) fn workspace(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join(FOLDER).join(WORKSPACE)
}

/// O token novo no arquivo só do dono e a ponte que o lê.
fn issue(root: &Path, port: u16, server: &Path) -> std::io::Result<(String, McpCommand)> {
    private_dir(&root.join(SECRET))?;
    let token = hangar_core::ids::random_hex(32);
    let credential = credential_path(root);
    Credential { url: format!("http://127.0.0.1:{port}{}", mcp::PATH), token: token.clone() }.write(&credential)?;
    let mcp = McpCommand { program: server.to_owned(),
        args: vec!["mcp-stdio".into(), "--call".into(), credential.to_string_lossy().into_owned()] };
    Ok((token, mcp))
}

/// A pasta da ligação com o agente e o arquivo do token novo, e o comando do pane.
fn prepare(hangar_dir: &Path, port: u16, server: &Path, agy: &Path, inherited: &dyn Fn(&str) -> Option<String>, call: &CallStart)
    -> std::io::Result<Prepared> {
    let root = hangar_dir.join(FOLDER);
    let workspace = workspace(hangar_dir);
    std::fs::create_dir_all(&workspace)?;
    let (token, mcp) = issue(&root, port, server)?;
    let agent = agent_path(&workspace);
    if let Some(parent) = agent.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tools = hangar_mcp_stdio::call::tools(grant_mode(call.mode));
    hangar_core::fs::atomic_write(&agent, hangar_antigravity::call::agent_markdown(&mcp, &call.instructions, tools).as_bytes())?;
    let command = hangar_antigravity::call::pane_command(agy, inherited, &call.mic);
    Ok(Prepared { root, workspace, token, command })
}

/// A pasta só do dono (0700), também quando já existia.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
