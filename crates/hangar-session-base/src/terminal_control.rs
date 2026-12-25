//! Observador tmux com tela-sombra VT100 em memória: streaming `%output` sem `capture-pane` a cada rodada.
use hangar_core::terminal_state::{self, PaneAnalysis};
use hangar_terminal_shadow::{DEFAULT_SCROLLBACK, SeedModes, ShadowScreen, unescape_tmux_output};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, VecDeque}, path::PathBuf, sync::{Arc, atomic::{AtomicU64, Ordering}}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, process::{Child, ChildStdin, ChildStdout, Command},
    sync::{Mutex, mpsc, oneshot, watch}, time::{Instant, timeout}};

const MAX_FRAME: usize = 8 * 1024 * 1024;
const MAX_LINE: usize = 1024 * 1024;
const MAX_ACTORS: usize = 64;
const MAX_CONSUMERS: usize = 256;
static NEXT_COMMAND: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureRequest {
    pub consumer: String,
    pub name: String,
    pub provider: String,
    pub binding: String,
    pub target: String,
    pub started: f64,
    pub lines: u32,
    pub colors: bool,
    pub join: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CaptureResult {
    pub binding: String,
    pub started: f64,
    pub text: String,
    pub analysis: PaneAnalysis,
    /// Quem era o pane nesta leitura; fora do JSON, que segue como era.
    #[serde(skip)]
    pub pane: Option<PaneIdentity>,
    /// Revisão do canal `watch` da tela-sombra no instante em que este quadro foi lido.
    #[serde(skip)]
    pub shadow_revision: u64,
}

/// Identidade do pane lida na mesma resposta dos metadados da captura.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneIdentity {
    pub id: String,
    pub name: String,
    pub created: u64,
    pub pane_pid: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalError(pub &'static str);
impl std::fmt::Display for TerminalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.0) }
}
impl std::error::Error for TerminalError {}
type Result<T> = std::result::Result<T, TerminalError>;

fn io_failure(code: &'static str, error: std::io::Error) -> TerminalError {
    tracing::warn!(code, io_kind = ?error.kind(), "observação terminal falhou");
    TerminalError(code)
}

#[derive(Clone, Debug, PartialEq)]
pub enum ControlEvent {
    Frame { identity: FrameIdentity, text: String, error: bool },
    Exit,
    /// Aviso de cliente ou de janela, sem o `%` (com `with_notices` ou `with_shadow`).
    Notice(String),
    /// Bytes crus de saída de um pane vindos de `%output` ou `%extended-output` (só com `with_shadow`).
    Output { pane: String, bytes: Vec<u8> },
    /// Controle de fluxo do tmux (`pause-after`): o pane pausou saída e exige retomada + resync.
    Paused(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameIdentity {
    pub timestamp: u64,
    pub command: u64,
    pub flags: u32,
}

#[derive(Default)]
pub struct ControlParser {
    pending: Vec<u8>,
    frame: Option<(FrameIdentity, Vec<u8>)>,
    notices: bool,
    shadow: bool,
}

/// Os avisos que mudam quem manda no tamanho da janela (medidos no tmux 3.7c em 05/10/2026: terminal que
/// liga, `%client-session-changed` e `%layout-change`; que redimensiona, `%layout-change`; que desliga,
/// `%client-detached`).
const NOTICES: [&[u8]; 4] = [b"%layout-change", b"%client-detached", b"%client-session-changed", b"%session-changed"];
/// Avisos estruturais extras que invalidam a tela-sombra em RAM (troca/fechamento de janela ou pane, copy-mode).
const SHADOW_NOTICES: [&[u8]; 9] = [
    b"%layout-change", b"%session-changed", b"%sessions-changed", b"%session-window-changed",
    b"%window-pane-changed", b"%window-close", b"%unlinked-window-close", b"%pane-mode-changed",
    b"%client-session-changed",
];
/// Vagas da fila do ator (32) que a leitura rápida nunca ocupa.
const PEEK_QUEUE_RESERVE: usize = 8;

fn notice(line: &[u8], list: &[&[u8]]) -> Option<String> {
    list.iter().find(|n| line.starts_with(n) && line.get(n.len()).is_none_or(|b| *b == b' '))
        .map(|n| String::from_utf8_lossy(&n[1..]).into_owned())
}
fn parse_output_event(line: &[u8]) -> Option<ControlEvent> {
    if let Some(rest) = line.strip_prefix(b"%output ") {
        let sp = rest.iter().position(|b| *b == b' ')?;
        let pane = std::str::from_utf8(&rest[..sp]).ok()?;
        if !pane_id(pane) { return None; }
        let bytes = unescape_tmux_output(&rest[sp + 1..]);
        return Some(ControlEvent::Output { pane: pane.to_owned(), bytes });
    }
    if let Some(rest) = line.strip_prefix(b"%extended-output ") {
        let sp = rest.iter().position(|b| *b == b' ')?;
        let pane = std::str::from_utf8(&rest[..sp]).ok()?;
        if !pane_id(pane) { return None; }
        let after_pane = &rest[sp + 1..];
        let sep = after_pane.windows(3).position(|w| w == b" : ")?;
        let bytes = unescape_tmux_output(&after_pane[sep + 3..]);
        return Some(ControlEvent::Output { pane: pane.to_owned(), bytes });
    }
    if let Some(rest) = line.strip_prefix(b"%pause ") {
        let pane = std::str::from_utf8(rest).ok()?.split_whitespace().next()?;
        if pane_id(pane) {
            return Some(ControlEvent::Paused(pane.to_owned()));
        }
    }
    None
}
fn marker(line: &[u8], prefix: &[u8]) -> Option<FrameIdentity> {
    let suffix = line.strip_prefix(prefix)?;
    let text = std::str::from_utf8(suffix).ok()?;
    let parts: Vec<_> = text.split(' ').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit())) { return None; }
    Some(FrameIdentity { timestamp: parts[0].parse().ok()?, command: parts[1].parse().ok()?, flags: parts[2].parse().ok()? })
}
impl ControlParser {
    /// Parser que também devolve os avisos de cliente e de janela, para o vigia de tamanho (T10). O do
    /// observador da prévia continua ignorando-os.
    pub fn with_notices() -> Self { Self { notices: true, ..Default::default() } }
    /// Parser da tela-sombra: entrega `%output`/`%extended-output`, `%pause` e avisos estruturais.
    pub fn with_shadow() -> Self { Self { notices: true, shadow: true, ..Default::default() } }
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<ControlEvent>> {
        if bytes.len() > MAX_FRAME { return Err(TerminalError("control payload too large")); }
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            if end > MAX_LINE { return Err(TerminalError("control line too large")); }
            let mut line: Vec<u8> = self.pending.drain(..=end).collect();
            line.pop();
            if let Some((identity, body)) = &mut self.frame {
                let success = marker(&line, b"%end ").as_ref() == Some(identity);
                let error = marker(&line, b"%error ").as_ref() == Some(identity);
                if success || error {
                    let (identity, body) = self.frame.take().unwrap();
                    let text = String::from_utf8(body).map_err(|_| TerminalError("invalid frame UTF-8"))?;
                    events.push(ControlEvent::Frame { identity, text, error });
                } else {
                    if body.len() + line.len() + 1 > MAX_FRAME { return Err(TerminalError("control frame too large")); }
                    body.extend(line); body.push(b'\n');
                }
            } else if let Some(identity) = marker(&line, b"%begin ") {
                self.frame = Some((identity, Vec::new()));
            }
            // Linha avulsa fora de bloco: saída de hook que o tmux atribuiu a este cliente (ele vira o
            // cliente "atual" ao anexar), em qualquer codificação. Não é quadro nosso; derrubar o
            // observador por ela não serve.
            else if !line.starts_with(b"%") {}
            // `%output` / `%extended-output` carregam bytes crus do PTY (UTF-8 pode vir partido entre linhas).
            else if line.starts_with(b"%output ") || line.starts_with(b"%extended-output ") {
                if self.shadow && let Some(out) = parse_output_event(&line) {
                    events.push(out);
                }
            }
            else if std::str::from_utf8(&line).is_err() { return Err(TerminalError("invalid notification UTF-8")); }
            else if line.starts_with(b"%exit") { events.push(ControlEvent::Exit); }
            else if self.shadow && let Some(out) = parse_output_event(&line) { events.push(out); }
            else if self.shadow && let Some(kind) = notice(&line, &SHADOW_NOTICES) { events.push(ControlEvent::Notice(kind)); }
            else if self.notices && !self.shadow && let Some(kind) = notice(&line, &NOTICES) { events.push(ControlEvent::Notice(kind)); }
            else if line.starts_with(b"%begin ") || line.starts_with(b"%end ") || line.starts_with(b"%error ") {
                return Err(TerminalError("invalid control frame"));
            }
        }
        if self.pending.len() > MAX_LINE { return Err(TerminalError("control line too large")); }
        Ok(events)
    }
    pub fn finish(&self) -> Result<()> {
        if self.pending.is_empty() && self.frame.is_none() { Ok(()) }
        else { Err(TerminalError("unfinished control frame")) }
    }
}
fn pane_id(pane: &str) -> bool {
    pane.strip_prefix('%').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
#[derive(Clone)]
pub struct Limits {
    pub startup: Duration,
    pub command: Duration,
    pub lease: Duration,
    pub retry: Duration,
}
impl Default for Limits {
    fn default() -> Self { Self { startup: Duration::from_secs(3), command: Duration::from_secs(2), lease: Duration::from_secs(90), retry: Duration::from_secs(2) } }
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Key { name: String, provider: String, binding: String, target: String }
impl From<&CaptureRequest> for Key {
    fn from(r: &CaptureRequest) -> Self { Self { name: r.name.clone(), provider: r.provider.clone(), binding: r.binding.clone(), target: r.target.clone() } }
}
enum Request {
    Capture(CaptureRequest, oneshot::Sender<Result<CaptureResult>>),
    Shadow(CaptureRequest, oneshot::Sender<Result<CaptureResult>>),
    PeekShadow {
        pane: String,
        expected_created: u64,
        lines: u32,
        colors: bool,
        join: bool,
        reply: oneshot::Sender<Option<(String, u64)>>,
    },
    Acquire(String, oneshot::Sender<Result<()>>),
    Release(String, oneshot::Sender<Result<()>>),
}
struct ActorEntry {
    tx: mpsc::Sender<Request>,
    changes: watch::Receiver<u64>,
}
#[derive(Default)]
struct Entries {
    actors: HashMap<Key, ActorEntry>,
    consumers: HashMap<String, (Key, Instant)>,
    failures: HashMap<Key, Failure>,
    consumer_locks: HashMap<String, Arc<Mutex<()>>>,
}
struct Failure { attempts: u32, until: Instant, error: TerminalError }
#[derive(Clone)]
pub struct TerminalPool {
    entries: Arc<Mutex<Entries>>,
    program: PathBuf,
    socket: Option<PathBuf>,
    limits: Limits,
}
impl Default for TerminalPool { fn default() -> Self { Self::new() } }
impl TerminalPool {
    pub fn new() -> Self { Self::with_program("tmux", None, Limits::default()) }
    pub fn with_program(program: impl Into<PathBuf>, socket: Option<PathBuf>, limits: Limits) -> Self {
        Self { entries: Arc::new(Mutex::new(Entries::default())), program: program.into(), socket, limits }
    }
    /// Confere se `mux_argv` aponta para o mesmo servidor tmux deste pool (fail-closed para flags desconhecidas).
    pub fn matches_mux(&self, mux_argv: &[String]) -> bool {
        if cfg!(windows) { return false; }
        let Some((program, prefix)) = mux_argv.split_first() else { return false };
        if std::path::Path::new(program).file_name() != self.program.file_name() {
            return false;
        }
        let mut custom_socket: Option<&str> = None;
        let mut iter = prefix.iter();
        while let Some(arg) = iter.next() {
            if arg == "-u" {
                continue;
            }
            if arg == "-S" {
                let Some(val) = iter.next() else { return false };
                custom_socket = Some(val.as_str());
                continue;
            }
            if let Some(val) = arg.strip_prefix("-S") && !val.is_empty() {
                custom_socket = Some(val);
                continue;
            }
            // Qualquer outra flag (`-L`, `-f`, flags agrupadas `-uS`/`-uL`, etc.): recusa por segurança.
            return false;
        }
        match (&self.socket, custom_socket) {
            (None, None) => true,
            (Some(a), Some(b)) => a == std::path::Path::new(b),
            _ => false,
        }
    }
    async fn consumer_lock(&self, consumer: &str) -> Result<Arc<Mutex<()>>> {
        let mut entries = self.entries.lock().await;
        entries.actors.retain(|_, entry| !entry.tx.is_closed());
        let live: std::collections::HashSet<_> = entries.actors.keys().cloned().collect();
        entries.consumers.retain(|_, (key, renewed)| live.contains(key) && renewed.elapsed() < self.limits.lease);
        let Entries { consumers, consumer_locks, .. } = &mut *entries;
        consumer_locks.retain(|name, lock| consumers.contains_key(name) || Arc::strong_count(lock) > 1);
        if !consumer_locks.contains_key(consumer) && consumer_locks.len() >= MAX_CONSUMERS {
            return Err(TerminalError("too many terminal consumers"));
        }
        Ok(consumer_locks.entry(consumer.into()).or_insert_with(|| Arc::new(Mutex::new(()))).clone())
    }
    async fn enqueue(&self, request: &CaptureRequest, message: Request) -> Result<()> {
        validate(request)?;
        if cfg!(windows) { return Err(TerminalError("terminal control unavailable")); }
        // Migração e release do mesmo consumidor precisam conservar sua ordem sem prender outras sessões.
        let serial = self.consumer_lock(&request.consumer).await?;
        let _consumer = serial.lock().await;
        let key = Key::from(request);
        let mut entries = self.entries.lock().await;
        entries.actors.retain(|_, entry| !entry.tx.is_closed());
        entries.failures.retain(|_, failure| Instant::now() < failure.until + self.limits.lease);
        if let Some(failure) = entries.failures.get(&key).filter(|failure| Instant::now() < failure.until) {
            return Err(failure.error.clone());
        }
        let live: std::collections::HashSet<_> = entries.actors.keys().cloned().collect();
        entries.consumers.retain(|_, (k, renewed)| live.contains(k) && renewed.elapsed() < self.limits.lease);
        if let Some(old) = entries.consumers.get(&request.consumer).filter(|(old, _)| *old != key).map(|(key, _)| key.clone()) {
            let receive = if let Some(entry) = entries.actors.get(&old) {
                let (reply, receive) = oneshot::channel();
                entry.tx.try_send(Request::Release(request.consumer.clone(), reply)).map_err(|_| TerminalError("terminal queue full"))?;
                Some(receive)
            } else { None };
            drop(entries);
            if let Some(receive) = receive {
                timeout(self.limits.command + self.limits.startup, receive).await.map_err(|_| TerminalError("terminal release timeout"))?
                    .map_err(|_| TerminalError("terminal observer closed"))??;
            }
            entries = self.entries.lock().await;
            entries.actors.retain(|_, entry| !entry.tx.is_closed());
            if let Some(failure) = entries.failures.get(&key).filter(|failure| Instant::now() < failure.until) {
                return Err(failure.error.clone());
            }
            entries.consumers.remove(&request.consumer);
        }
        if !entries.consumers.contains_key(&request.consumer) && entries.consumers.len() >= MAX_CONSUMERS { return Err(TerminalError("too many terminal consumers")); }
        if !entries.actors.contains_key(&key) {
            if entries.actors.len() >= MAX_ACTORS { return Err(TerminalError("too many terminal observers")); }
            if !entries.failures.contains_key(&key) && entries.actors.len() + entries.failures.len() >= MAX_CONSUMERS {
                return Err(TerminalError("too many terminal retries"));
            }
            let (tx, rx) = mpsc::channel(32);
            let (changes_tx, changes_rx) = watch::channel(0u64);
            entries.actors.insert(key.clone(), ActorEntry { tx, changes: changes_rx });
            let (program, socket, limits) = (self.program.clone(), self.socket.clone(), self.limits.clone());
            let shared = self.entries.clone();
            tokio::spawn(async move { actor(program, socket, key, limits, rx, shared, changes_tx).await; });
        }
        let key = Key::from(request);
        entries.actors[&key].tx.try_send(message).map_err(|_| TerminalError("terminal queue full"))?;
        entries.consumers.insert(request.consumer.clone(), (key, Instant::now()));
        Ok(())
    }
    pub async fn acquire(&self, request: CaptureRequest) -> Result<()> {
        let (reply, receive) = oneshot::channel();
        self.enqueue(&request, Request::Acquire(request.consumer.clone(), reply)).await?;
        timeout(self.limits.startup + self.limits.command * 4, receive).await.map_err(|_| TerminalError("terminal acquire timeout"))?
            .map_err(|_| TerminalError("terminal observer closed"))?
    }
    /// Assina mudanças da tela-sombra deste alvo se o observador já estiver ativo (sem abrir processo).
    pub async fn subscribe(&self, request: &CaptureRequest) -> Option<watch::Receiver<u64>> {
        let entries = self.entries.lock().await;
        entries.actors.get(&Key::from(request))
            .filter(|entry| !entry.tx.is_closed())
            .map(|entry| entry.changes.clone())
    }
    /// Assina mudanças da tela-sombra de uma sessão pelo nome/alvo, se já houver observador ativo.
    pub async fn subscribe_by_session(&self, name: &str, target: &str) -> Option<watch::Receiver<u64>> {
        if cfg!(windows) { return None; }
        let entries = self.entries.lock().await;
        select_actor(&entries.actors, name, target).map(|entry| entry.changes.clone())
    }
    /// Lê a tela-sombra já ativa em RAM para `(name, pane, expected_created)` sem abrir observador nem registrar consumidor.
    /// Devolve `None` quando não há observador pronto, quando o pane/vida não coincide ou quando a sombra está suja.
    pub async fn peek_shadow(&self, name: &str, pane: &str, expected_created: u64, lines: u32, colors: bool, join: bool) -> Option<(String, u64)> {
        if cfg!(windows) || expected_created == 0 || lines as usize > DEFAULT_SCROLLBACK { return None; }
        let tx = {
            let entries = self.entries.lock().await;
            select_actor(&entries.actors, name, pane).map(|entry| entry.tx.clone())
        }?;
        // A leitura abandonada pelo prazo segue na fila: sem reserva, o `Monitor` receberia "terminal queue full".
        if tx.capacity() < PEEK_QUEUE_RESERVE { return None; }
        let (reply, receive) = oneshot::channel();
        if tx.try_send(Request::PeekShadow { pane: pane.to_owned(), expected_created, lines, colors, join, reply }).is_err() {
            return None;
        }
        timeout(Duration::from_millis(100), receive).await.ok()?.ok()?
    }
    /// Adquire o observador e devolve o canal `watch` acordado a cada delta de `%output` ou mudança de layout.
    pub async fn watch(&self, request: CaptureRequest) -> Result<watch::Receiver<u64>> {
        self.acquire(request.clone()).await?;
        self.subscribe(&request).await.ok_or(TerminalError("terminal observer closed"))
    }
    pub async fn capture(&self, request: CaptureRequest) -> Result<CaptureResult> {
        let (reply, receive) = oneshot::channel();
        self.enqueue(&request, Request::Capture(request.clone(), reply)).await?;
        timeout(self.limits.startup + self.limits.command * 6, receive).await.map_err(|_| TerminalError("terminal capture timeout"))?
            .map_err(|_| TerminalError("terminal observer closed"))?
    }
    /// Leitura rápida direto da tela-sombra em RAM (zero comandos tmux em regime permanente).
    /// Quando ainda não semeada ou invalidada por mudança de layout/pausa, sincroniza via `capture`.
    pub async fn capture_shadow(&self, request: CaptureRequest) -> Result<CaptureResult> {
        let (reply, receive) = oneshot::channel();
        self.enqueue(&request, Request::Shadow(request.clone(), reply)).await?;
        timeout(self.limits.startup + self.limits.command * 6, receive).await.map_err(|_| TerminalError("terminal capture timeout"))?
            .map_err(|_| TerminalError("terminal observer closed"))?
    }
    /// Tentativas da falha guardada para esta captura, se `error` é ela: o número só muda quando o
    /// pool tentou de novo de verdade (até lá ele devolve a mesma falha sem tentar). `None`: falha
    /// que o pool não guarda (prazo, fila cheia), tentada de novo a cada pedido.
    pub async fn failure_attempts(&self, request: &CaptureRequest, error: &TerminalError) -> Option<u32> {
        self.entries.lock().await.failures.get(&Key::from(request)).filter(|f| f.error == *error).map(|f| f.attempts)
    }
    pub async fn release(&self, consumer: &str) -> Result<()> {
        {
            let entries = self.entries.lock().await;
            if !entries.consumers.contains_key(consumer)
                && entries.consumer_locks.get(consumer).is_none_or(|lock| Arc::strong_count(lock) == 1) { return Ok(()); }
        }
        let serial = self.consumer_lock(consumer).await?;
        let _consumer = serial.lock().await;
        let (reply, receive) = oneshot::channel();
        {
            let mut entries = self.entries.lock().await;
            let tx = entries.consumers.get(consumer).and_then(|(k, _)| entries.actors.get(k)).filter(|entry| !entry.tx.is_closed()).map(|entry| entry.tx.clone());
            if let Some(tx) = tx {
                tx.try_send(Request::Release(consumer.into(), reply)).map_err(|_| TerminalError("terminal queue full"))?;
            } else { entries.consumers.remove(consumer); return Ok(()); }
            entries.consumers.remove(consumer);
        }
        timeout(self.limits.command + self.limits.startup, receive).await.map_err(|_| TerminalError("terminal release timeout"))?
            .map_err(|_| TerminalError("terminal observer closed"))?
    }
}
fn validate(r: &CaptureRequest) -> Result<()> {
    let bounded = |s: &str, max: usize| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control);
    if !bounded(&r.consumer, 256) || !bounded(&r.binding, 1024) || !bounded(&r.target, 256) || !r.started.is_finite() || r.lines > 10000
        || !matches!(r.provider.as_str(), "claude" | "codex" | "pi" | "omp" | "kimi" | "antigravity" | "opencode") || !bounded(&r.name, 64)
        || !r.name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(TerminalError("invalid capture request"));
    }
    if !pane_id(&r.target) {
        let Some(rest) = r.target.strip_prefix(&format!("={}:" , r.name)) else { return Err(TerminalError("invalid terminal target")); };
        if rest.len() > 64 || !rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
            return Err(TerminalError("invalid terminal target"));
        }
    }
    Ok(())
}
/// Política única de seleção de ator usada por `peek_shadow` e `subscribe_by_session`,
/// garantindo que a leitura em RAM e a assinatura do `watch` acompanhem sempre o mesmo observador.
fn select_actor<'a>(actors: &'a HashMap<Key, ActorEntry>, name: &str, target: &str) -> Option<&'a ActorEntry> {
    if let Some((_, entry)) = actors.iter()
        .filter(|(k, e)| !e.tx.is_closed() && k.name == name && k.target == target)
        .min_by_key(|(k, _)| (&k.binding, &k.provider))
    {
        return Some(entry);
    }
    if !pane_id(target) {
        return None;
    }
    let session_target = format!("={name}:");
    let mut matches = actors.iter().filter(|(k, e)| !e.tx.is_closed() && k.name == name);
    let first = matches.next()?;
    if matches.next().is_none() && first.0.target == session_target {
        Some(first.1)
    } else {
        None
    }
}

fn quote(value: &str) -> String { format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$")) }

#[derive(Clone, PartialEq, Eq)]
struct PaneInfo { id: String, name: String, columns: usize, rows: usize, cursor_x: usize, cursor_y: usize, alternate: bool,
    /// `session_created` e `pane_pid`, quando o multiplexador os devolveu inteiros.
    life: Option<(u64, i64)>,
    /// Modos e região de rolagem reportados pelo tmux (opcionais para compatibilidade com stubs de 7/9 campos).
    modes: SeedModes,
    /// Linhas atuais no scrollback do tmux (`#{history_size}`), quando reportadas.
    history_size: Option<usize> }
impl PaneInfo {
    fn parse(text: &str, name: &str) -> Result<Self> {
        let fields: Vec<_> = text.trim_end_matches('\n').split('\t').collect();
        // Os campos após os 7 básicos são acréscimo (identidade + modos + histórico): stubs antigos seguem aceitos.
        if !matches!(fields.len(), 7 | 9 | 14 | 15) || !pane_id(fields[0]) || fields[1] != name || !matches!(fields[6], "0" | "1") {
            return Err(TerminalError("invalid terminal metadata"));
        }
        let number = |index: usize| fields[index].parse::<usize>().map_err(|_| TerminalError("invalid terminal metadata"));
        let life = fields.get(7).and_then(|created| created.parse().ok()).zip(fields.get(8).and_then(|pid| pid.parse().ok()));
        let modes = if fields.len() >= 14 {
            SeedModes {
                origin: fields[9] == "1",
                scroll_region: fields[10].parse::<usize>().ok().zip(fields[11].parse::<usize>().ok()),
                insert: fields[12] == "1",
                wrap: fields[13] != "0",
            }
        } else {
            SeedModes::default()
        };
        let history_size = fields.get(14).and_then(|value| value.parse::<usize>().ok());
        let info = Self { id: fields[0].into(), name: fields[1].into(), columns: number(2)?, rows: number(3)?, cursor_x: number(4)?, cursor_y: number(5)?, alternate: fields[6] == "1", life, modes, history_size };
        if info.columns == 0 || info.rows == 0 || info.cursor_x > info.columns || info.cursor_y >= info.rows { return Err(TerminalError("invalid terminal cursor")); }
        Ok(info)
    }
    fn identity(&self) -> Option<PaneIdentity> {
        self.life.map(|(created, pane_pid)| PaneIdentity { id: self.id.clone(), name: self.name.clone(), created, pane_pid })
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum SeedPhase {
    Idle,
    /// Entre o quadro de `info()` e o `HG_END` do próprio `info()`: ainda aplica `%output` na sombra
    /// (para o caminho rápido sem re-seed), mas anota `dirty` caso `capture()` decida semear em seguida.
    AfterInfo { dirty: bool },
    /// Da fila residual pós-`info()` até o `HG_END` do `capture-pane`: qualquer `%output`, `%pause`
    /// ou aviso nesse intervalo pode dessincronizar cursor/modos da grade capturada e invalida a semeadura.
    Seeding { dirty: bool },
}

#[derive(Clone, Copy)]
enum CommandTrack {
    None,
    AfterMiddle,
    Seed { initial_dirty: bool },
}

struct Observer {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    parser: ControlParser,
    events: VecDeque<ControlEvent>,
    pane: Option<PaneInfo>,
    explicit_pane: bool,
    limits: Limits,
    shadow: Option<ShadowScreen>,
    shadow_life: Option<(u64, i64)>,
    shadow_dirty: bool,
    shadow_disabled: bool,
    seed_phase: SeedPhase,
    paused_pane: bool,
    changes: watch::Sender<u64>,
}
impl Observer {
    async fn spawn(program: PathBuf, socket: Option<PathBuf>, key: &Key, limits: Limits, changes: watch::Sender<u64>) -> Result<Self> {
        let mut command = Command::new(program);
        if let Some(socket) = socket { command.arg("-S").arg(socket); }
        // Sem read-only (senão o tmux recusa `send-keys` externo); `pause-after=5` habilita `%output` com contrapressão.
        command.args(["-u", "-C", "-N", "attach-session", "-E", "-f", "ignore-size,pause-after=5", "-t"]).arg(format!("={}", key.name))
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
        let mut child = command.spawn().map_err(|e| io_failure("cannot start terminal observer", e))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut observer = Self {
            child, stdin, stdout, parser: ControlParser::with_shadow(), events: VecDeque::new(),
            pane: None, explicit_pane: pane_id(&key.target), limits, shadow: None, shadow_life: None,
            shadow_dirty: true, shadow_disabled: false, seed_phase: SeedPhase::Idle, paused_pane: false, changes,
        };
        let initialized = timeout(observer.limits.startup, observer.frame()).await
            .map_err(|_| TerminalError("terminal startup timeout")).and_then(|r| r);
        if let Err(e) = initialized { observer.stop().await; return Err(e); }
        match observer.info(key).await {
            Ok((info, _)) => observer.pane = Some(info),
            Err(e) => { observer.stop().await; return Err(e); }
        }
        Ok(observer)
    }
    fn notify_change(&self) {
        self.changes.send_modify(|rev| *rev = rev.wrapping_add(1));
    }
    fn event(&mut self, event: ControlEvent) -> Result<Option<(FrameIdentity, String)>> {
        match event {
            ControlEvent::Frame { identity, text, error: false } => Ok(Some((identity, text))),
            ControlEvent::Frame { error: true, .. } => Err(TerminalError("tmux command failed")),
            ControlEvent::Exit => Err(TerminalError("terminal observer exited")),
            ControlEvent::Output { pane, bytes } => {
                if self.pane.as_ref().is_some_and(|info| info.id == pane) {
                    if let SeedPhase::Seeding { dirty } = &mut self.seed_phase {
                        if !bytes.is_empty() {
                            *dirty = true;
                            self.notify_change();
                        }
                    } else {
                        if let SeedPhase::AfterInfo { dirty } = &mut self.seed_phase
                            && !bytes.is_empty()
                        {
                            *dirty = true;
                        }
                        if !self.shadow_dirty
                            && !self.shadow_disabled
                            && let Some(shadow) = &mut self.shadow
                        {
                            let outcome = shadow.feed(&bytes);
                            if outcome.budget_exceeded {
                                self.shadow = None;
                                self.shadow_disabled = true;
                                self.shadow_dirty = true;
                                self.notify_change();
                            } else {
                                if outcome.needs_resync {
                                    self.shadow_dirty = true;
                                }
                                if outcome.changed || outcome.needs_resync {
                                    self.notify_change();
                                }
                            }
                        } else if !bytes.is_empty() && !self.shadow_disabled {
                            // Sombra desligada não volta nesta vida: acordar a cada saída só multiplicaria capturas diretas.
                            self.notify_change();
                        }
                    }
                }
                Ok(None)
            }
            ControlEvent::Paused(pane) => {
                if self.pane.as_ref().is_some_and(|info| info.id == pane) {
                    self.paused_pane = true;
                    self.shadow_dirty = true;
                    if let SeedPhase::AfterInfo { dirty } | SeedPhase::Seeding { dirty } = &mut self.seed_phase {
                        *dirty = true;
                    }
                    self.notify_change();
                }
                Ok(None)
            }
            ControlEvent::Notice(kind) => {
                // Troca de janela na sessão invalida alvos relativos (`=nome:`), não um ID explícito `%N`.
                if !(kind == "session-window-changed" && self.explicit_pane) {
                    self.shadow_dirty = true;
                    if let SeedPhase::AfterInfo { dirty } | SeedPhase::Seeding { dirty } = &mut self.seed_phase {
                        *dirty = true;
                    }
                    self.notify_change();
                }
                Ok(None)
            }
        }
    }
    async fn read(&mut self) -> Result<()> {
        let mut buffer = [0u8; 8192];
        let n = self.stdout.read(&mut buffer).await.map_err(|e| io_failure("terminal read failed", e))?;
        if n == 0 { self.parser.finish()?; return Err(TerminalError("terminal observer EOF")); }
        self.events.extend(self.parser.push(&buffer[..n])?);
        if self.events.len() > 4096 { return Err(TerminalError("terminal event queue full")); }
        Ok(())
    }
    /// Drena sem bloquear o que já chegou no pipe do tmux antes de responder da tela-sombra:
    /// devolve `Ok(true)` quando o pipe esvaziou e `Ok(false)` se atingiu o teto de leituras.
    async fn drain_pending(&mut self) -> Result<bool> {
        let mut buffer = [0u8; 8192];
        let mut drained = false;
        for _ in 0..32 {
            while let Some(event) = self.events.pop_front() {
                if self.event(event)?.is_some() {
                    return Err(TerminalError("unexpected control frame"));
                }
            }
            let read = tokio::select! {
                biased;
                res = self.stdout.read(&mut buffer) => Some(res),
                _ = std::future::ready(()) => None,
            };
            match read {
                None => { drained = true; break; }
                Some(Ok(0)) => { self.parser.finish()?; return Err(TerminalError("terminal observer EOF")); }
                Some(Ok(n)) => {
                    self.events.extend(self.parser.push(&buffer[..n])?);
                    if self.events.len() > 4096 { return Err(TerminalError("terminal event queue full")); }
                }
                Some(Err(e)) => return Err(io_failure("terminal read failed", e)),
            }
        }
        while let Some(event) = self.events.pop_front() {
            if self.event(event)?.is_some() {
                return Err(TerminalError("unexpected control frame"));
            }
        }
        Ok(drained)
    }
    async fn frame(&mut self) -> Result<(FrameIdentity, String)> {
        loop {
            while let Some(event) = self.events.pop_front() {
                if let Some(frame) = self.event(event)? { return Ok(frame); }
            }
            self.read().await?;
        }
    }
    async fn command(&mut self, command: String) -> Result<String> {
        self.command_inner(command, CommandTrack::None).await.map(|(body, _)| body)
    }
    async fn command_inner(&mut self, command: String, track: CommandTrack) -> Result<(String, bool)> {
        if self.parser.frame.is_some() { return Err(TerminalError("unexpected control frame")); }
        if let CommandTrack::Seed { initial_dirty } = track {
            self.seed_phase = SeedPhase::Seeding { dirty: initial_dirty };
        }
        let outcome = async {
            while let Some(event) = self.events.pop_front() {
                if self.event(event)?.is_some() { return Err(TerminalError("unexpected control frame")); }
            }
            let nonce = format!("{}_{}", std::process::id(), NEXT_COMMAND.fetch_add(1, Ordering::Relaxed));
            let start = format!("HG_START_{nonce}");
            let end = format!("HG_END_{nonce}");
            let command = format!("display-message -p {start} ; {} ; display-message -p {end}\n", command.trim_end_matches('\n'));
            timeout(self.limits.command, async {
                self.stdin.write_all(command.as_bytes()).await.map_err(|e| io_failure("terminal write failed", e))?;
                self.stdin.flush().await.map_err(|e| io_failure("terminal write failed", e))?;
                let (first, text) = self.frame().await?;
                if text != format!("{start}\n") { return Err(TerminalError("terminal command marker mismatch")); }
                let (middle, body) = self.frame().await?;
                if matches!(track, CommandTrack::AfterMiddle) {
                    self.seed_phase = SeedPhase::AfterInfo { dirty: false };
                }
                let (last, text) = self.frame().await?;
                if text != format!("{end}\n") || first.command >= middle.command || middle.command >= last.command
                    || first.flags != middle.flags || middle.flags != last.flags {
                    return Err(TerminalError("terminal command marker mismatch"));
                }
                let dirty = matches!(
                    self.seed_phase,
                    SeedPhase::AfterInfo { dirty: true } | SeedPhase::Seeding { dirty: true }
                );
                Ok((body, dirty))
            }).await.map_err(|_| TerminalError("terminal command timeout")).and_then(|r| r)
        }.await;
        self.seed_phase = SeedPhase::Idle;
        outcome
    }
    async fn info(&mut self, key: &Key) -> Result<(PaneInfo, bool)> {
        let (text, dirty) = self.command_inner(format!(
            "display-message -p -t {} \"#{{pane_id}}\\t#{{session_name}}\\t#{{pane_width}}\\t#{{pane_height}}\\t#{{cursor_x}}\\t#{{cursor_y}}\\t#{{alternate_on}}\\t#{{session_created}}\\t#{{pane_pid}}\\t#{{origin_flag}}\\t#{{scroll_region_upper}}\\t#{{scroll_region_lower}}\\t#{{insert_flag}}\\t#{{wrap_flag}}\\t#{{history_size}}\"\n",
            quote(&key.target)
        ), CommandTrack::AfterMiddle).await?;
        let info = PaneInfo::parse(&text, &key.name)?;
        if self.pane.as_ref().is_some_and(|old| old.id != info.id) { return Err(TerminalError("terminal target changed")); }
        Ok((info, dirty))
    }
    async fn peek_shadow(&mut self, key: &Key, pane: &str, expected_created: u64, lines: u32, colors: bool, join: bool) -> Result<Option<(String, u64)>> {
        if !self.drain_pending().await? {
            return Ok(None);
        }
        if self.shadow_disabled || lines as usize > DEFAULT_SCROLLBACK || self.paused_pane || self.shadow_dirty {
            return Ok(None);
        }
        let Some(info) = self.pane.as_ref() else { return Ok(None); };
        let pane_matches = if pane_id(pane) { info.id == pane } else { key.target == pane };
        let life_matches = expected_created != 0
            && self.shadow_life == info.life
            && info.life.is_some_and(|(created, _)| created == expected_created);
        if !pane_matches || !life_matches {
            return Ok(None);
        }
        let Some(shadow) = self.shadow.as_ref() else { return Ok(None); };
        if shadow.missing_alt_history(lines) {
            return Ok(None);
        }
        let text = shadow.render(lines, colors, join);
        let rev = *self.changes.borrow();
        Ok(Some((text, rev)))
    }
    async fn capture_shadow(&mut self, key: &Key, request: CaptureRequest) -> Result<CaptureResult> {
        let drained = self.drain_pending().await?;
        let within_budget = request.lines as usize <= DEFAULT_SCROLLBACK;
        if drained
            && !self.shadow_disabled
            && within_budget
            && !self.paused_pane
            && !self.shadow_dirty
            && let Some(info) = self.pane.as_ref()
            && self.shadow_life == info.life
            && let Some(shadow) = self.shadow.as_ref()
            && !shadow.missing_alt_history(request.lines)
        {
            let pane = info.identity();
            let text = shadow.render(request.lines, request.colors, request.join);
            let analysis = terminal_state::analyze(&text);
            let shadow_revision = *self.changes.borrow();
            return Ok(CaptureResult { binding: request.binding, started: request.started, text, analysis, pane, shadow_revision });
        }
        self.capture(key, request).await
    }
    async fn capture(&mut self, key: &Key, request: CaptureRequest) -> Result<CaptureResult> {
        let _ = self.drain_pending().await?;
        if self.paused_pane {
            if let Some(id) = self.pane.as_ref().map(|p| p.id.clone()) {
                self.command(format!("refresh-client -A {}\n", quote(&format!("{id}:continue")))).await?;
            }
            self.paused_pane = false;
            self.shadow_dirty = true;
        }
        // Barreira FIFO + prova de identidade/geometria: todo `%output` e `%layout-change` anterior
        // no servidor tmux chega antes da resposta deste `display-message`.
        let prev_alternate = self.pane.as_ref().map(|p| p.alternate);
        let prev_modes = self.pane.as_ref().map(|p| p.modes);
        let (info, info_dirty) = self.info(key).await?;
        self.pane = Some(info.clone());
        let pane = info.identity();
        let within_budget = request.lines as usize <= DEFAULT_SCROLLBACK;
        let alt_needs_direct = info.alternate && request.lines > 0 && info.history_size.is_some_and(|h| h > 0);
        let shadow_state_valid = self.shadow.as_ref().is_some_and(|s| {
                s.dimensions() == (info.columns, info.rows)
                    && info.history_size.is_none_or(|h| h >= s.history_size())
            })
            && self.shadow_life == info.life
            && prev_alternate == Some(info.alternate)
            && prev_modes == Some(info.modes);
        if !shadow_state_valid {
            // Invalida a sombra antes de decidir se re-semeia ou cai na captura direta,
            // impedindo que uma sombra de PID/histórico/modos antigos continue marcada como limpa.
            self.shadow_dirty = true;
        }
        let shadow_can_serve = shadow_state_valid
            && !self.shadow_dirty
            && !self.shadow_disabled
            && within_budget
            && !alt_needs_direct
            && self.shadow.as_ref().is_some_and(|s| !s.missing_alt_history(request.lines));
        if shadow_can_serve {
            let shadow = self.shadow.as_ref().unwrap();
            let text = shadow.render(request.lines, request.colors, request.join);
            let analysis = terminal_state::analyze(&text);
            let shadow_revision = *self.changes.borrow();
            return Ok(CaptureResult { binding: request.binding, started: request.started, text, analysis, pane, shadow_revision });
        }
        if within_budget && !self.shadow_disabled && !alt_needs_direct {
            // Qualquer `%output`/`%pause`/aviso entre o quadro de `info()` (incluindo eventos
            // já enfileirados após seu `HG_END`) e o `HG_END` do `capture-pane` marca `dirty`:
            // não devolve esta captura pela sombra inconsistente e mantém o re-seed pendente.
            let (seeded_text, dirty) = self.command_inner(format!(
                "capture-pane -p -e -J -t {} -S -{}\n",
                quote(&info.id),
                DEFAULT_SCROLLBACK,
            ), CommandTrack::Seed { initial_dirty: info_dirty }).await?;
            let shadow = self.shadow.get_or_insert_with(|| {
                ShadowScreen::new(info.columns, info.rows, DEFAULT_SCROLLBACK)
            });
            let ok = shadow.seed(info.columns, info.rows, info.cursor_x, info.cursor_y, info.alternate, info.modes, &seeded_text);
            if ok {
                if info.alternate && let Some(history_size) = info.history_size {
                    shadow.set_alt_screen_has_history(history_size > 0);
                }
                if !dirty && !shadow.missing_alt_history(request.lines) {
                    self.shadow_dirty = false;
                    self.shadow_life = info.life;
                    let text = shadow.render(request.lines, request.colors, request.join);
                    self.notify_change();
                    let shadow_revision = *self.changes.borrow();
                    let analysis = terminal_state::analyze(&text);
                    return Ok(CaptureResult { binding: request.binding, started: request.started, text, analysis, pane, shadow_revision });
                }
                if !dirty {
                    self.shadow_dirty = false;
                    self.shadow_life = info.life;
                } else {
                    self.shadow_dirty = true;
                }
            } else {
                self.shadow = None;
                self.shadow_life = None;
                self.shadow_disabled = true;
                self.shadow_dirty = true;
            }
        }
        let text = self.command(format!("capture-pane -p {}{}-t {} -S -{}\n", if request.colors { "-e " } else { "" }, if request.join { "-J " } else { "" }, quote(&info.id), request.lines)).await?;
        let shadow_revision = *self.changes.borrow();
        let analysis = terminal_state::analyze(&text);
        Ok(CaptureResult { binding: request.binding, started: request.started, text, analysis, pane, shadow_revision })
    }
    async fn stop(&mut self) {
        self.pane = None; self.shadow = None; self.shadow_life = None; self.events.clear();
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }
}
async fn record_failure(entries: &Mutex<Entries>, key: &Key, limits: &Limits, requests: &mut mpsc::Receiver<Request>, error: &TerminalError) {
    let mut entries = entries.lock().await;
    requests.close();
    let attempts = entries.failures.get(key).map_or(0, |failure| failure.attempts.saturating_add(1));
    let pause = limits.retry.saturating_mul(1 << attempts.min(5)).min(Duration::from_secs(60));
    entries.failures.insert(key.clone(), Failure { attempts, until: Instant::now() + pause, error: error.clone() });
}
async fn actor(program: PathBuf, socket: Option<PathBuf>, key: Key, limits: Limits, mut requests: mpsc::Receiver<Request>, entries: Arc<Mutex<Entries>>, changes: watch::Sender<u64>) {
    let mut observer = match Observer::spawn(program, socket, &key, limits.clone(), changes).await {
        Ok(observer) => observer,
        Err(e) => { record_failure(&entries, &key, &limits, &mut requests, &e).await; while let Some(r) = requests.recv().await { reject(r, e.clone()); } return; }
    };
    let mut consumers: HashMap<String, Instant> = HashMap::new();
    let mut expiry = tokio::time::interval(limits.lease.min(Duration::from_secs(1)).max(Duration::from_millis(10)));
    expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut failure = TerminalError("terminal observer closed");
    let mut failure_recorded = false;
    loop {
        while let Some(event) = observer.events.pop_front() {
            match observer.event(event) {
                Ok(None) => {},
                Ok(Some(_)) => { failure = TerminalError("unexpected control frame"); break; },
                Err(e) => { failure = e; break; },
            }
        }
        if failure.0 != "terminal observer closed" { break; }
        tokio::select! {
            _ = expiry.tick() => {
                consumers.retain(|_, renewed| renewed.elapsed() < limits.lease);
                if consumers.is_empty() && requests.is_empty() { break; }
            }
            request = requests.recv() => match request {
                Some(Request::Acquire(consumer, reply)) => { if reply.is_closed() { continue; } consumers.insert(consumer, Instant::now()); let _ = reply.send(Ok(())); }
                Some(Request::Capture(request, reply)) => {
                    if reply.is_closed() { continue; }
                    consumers.insert(request.consumer.clone(), Instant::now());
                    let result = observer.capture(&key, request).await;
                    if let Err(e) = &result {
                        failure = e.clone();
                        record_failure(&entries, &key, &limits, &mut requests, e).await;
                        failure_recorded = true;
                    } else { entries.lock().await.failures.remove(&key); }
                    let _ = reply.send(result);
                    if failure.0 != "terminal observer closed" { break; }
                }
                Some(Request::Shadow(request, reply)) => {
                    if reply.is_closed() { continue; }
                    consumers.insert(request.consumer.clone(), Instant::now());
                    let result = observer.capture_shadow(&key, request).await;
                    if let Err(e) = &result {
                        failure = e.clone();
                        record_failure(&entries, &key, &limits, &mut requests, e).await;
                        failure_recorded = true;
                    } else { entries.lock().await.failures.remove(&key); }
                    let _ = reply.send(result);
                    if failure.0 != "terminal observer closed" { break; }
                }
                Some(Request::PeekShadow { pane, expected_created, lines, colors, join, reply }) => {
                    if reply.is_closed() { continue; }
                    match observer.peek_shadow(&key, &pane, expected_created, lines, colors, join).await {
                        Ok(hit) => { let _ = reply.send(hit); }
                        Err(e) => {
                            failure = e.clone();
                            record_failure(&entries, &key, &limits, &mut requests, &e).await;
                            failure_recorded = true;
                            let _ = reply.send(None);
                            break;
                        }
                    }
                }
                Some(Request::Release(consumer, reply)) => {
                    consumers.remove(&consumer);
                    if consumers.is_empty() { requests.close(); observer.stop().await; let _ = reply.send(Ok(())); break; }
                    let _ = reply.send(Ok(()));
                }
                None => break,
            },
            read = observer.read() => if let Err(e) = read { failure = e; break; },
        }
    }
    if !failure_recorded && failure.0 != "terminal observer closed" {
        record_failure(&entries, &key, &limits, &mut requests, &failure).await;
    }
    requests.close(); observer.stop().await;
    while let Some(request) = requests.recv().await { reject(request, failure.clone()); }
}
fn reject(request: Request, error: TerminalError) {
    match request {
        Request::Capture(_, reply) | Request::Shadow(_, reply) => { let _ = reply.send(Err(error)); },
        Request::PeekShadow { reply, .. } => { let _ = reply.send(None); },
        Request::Acquire(_, reply) | Request::Release(_, reply) => { let _ = reply.send(Err(error)); },
    }
}

/// Vigia de uma sessão (T10): um cliente de controle próprio, sem saída e sem mandar no tamanho
/// (`ignore-size,no-output`), que repassa os avisos de cliente e de janela. Não digita nem lê o pane. Sai
/// quando a tarefa é abortada (o `kill_on_drop` encerra o cliente) ou quando o tmux encerra o cliente.
///
/// No Windows recusa, como o observador da prévia (`enqueue`): o psmux não avisa a mudança de tamanho
/// feita por um cliente, e um cliente de controle do Hangar entraria no `#{session_attached}` com que o
/// `TerminalDriver::mods_clients` conta os terminais ligados lá.
pub fn watch_notices(mux_argv: &[String], name: &str) -> Result<(mpsc::Receiver<String>, tokio::task::JoinHandle<()>)> {
    if cfg!(windows) { return Err(TerminalError("terminal control unavailable")); }
    let (program, prefix) = mux_argv.split_first().ok_or(TerminalError("terminal mux missing"))?;
    // Sem a autoridade privada do servidor, como os outros comandos do multiplexador.
    let mut command = crate::terminal_input::child_command(program);
    command.args(prefix).args(["-u", "-C", "-N", "attach-session", "-E", "-f", "ignore-size,no-output", "-t"]).arg(format!("={name}"))
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| io_failure("cannot start terminal watch", e))?;
    let stdin = child.stdin.take();
    let mut stdout = child.stdout.take().ok_or(TerminalError("terminal watch without output"))?;
    let (tx, rx) = mpsc::channel(16);
    let task = tokio::spawn(async move {
        // Vivos enquanto a tarefa vive: o stdin aberto segura o cliente, e o `kill_on_drop` o encerra no fim.
        let (_stdin, _child) = (stdin, child);
        let mut parser = ControlParser::with_notices();
        let mut buffer = [0u8; 8192];
        loop {
            let n = match stdout.read(&mut buffer).await {
                Ok(n) => n,
                Err(error) => {
                    tracing::warn!(code = "terminal watch read failed", io_kind = ?error.kind(), "vigia de tamanho do terminal encerrado");
                    return;
                }
            };
            if n == 0 {
                tracing::warn!(code = "terminal watch EOF", "vigia de tamanho do terminal encerrado");
                return;
            }
            let events = match parser.push(&buffer[..n]) {
                Ok(events) => events,
                Err(error) => {
                    tracing::warn!(code = error.0, "vigia de tamanho do terminal encerrado");
                    return;
                }
            };
            for event in events {
                match event {
                    // Fila cheia: já há uma reposição pendente, e a próxima lê o estado atual.
                    ControlEvent::Notice(kind) => if tx.try_send(kind).is_err() && tx.is_closed() { return },
                    ControlEvent::Exit => return,
                    ControlEvent::Frame { .. } | ControlEvent::Output { .. } | ControlEvent::Paused(_) => {}
                }
            }
        }
    });
    Ok((rx, task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_identity_is_an_addition_that_never_fails_the_capture() {
        let full = PaneInfo::parse("%3\tfixture\t80\t24\t0\t0\t0\t1794329077\t1042814\n", "fixture").unwrap();
        assert_eq!(full.identity(), Some(PaneIdentity { id: "%3".into(), name: "fixture".into(), created: 1794329077, pane_pid: 1042814 }));
        // Quem responde só os sete campos de antes, ou não sabe os dois novos, segue capturando sem a identidade.
        for text in ["%3\tfixture\t80\t24\t0\t0\t0\n", "%3\tfixture\t80\t24\t0\t0\t0\t\t\n", "%3\tfixture\t80\t24\t0\t0\t0\t1794329077\t\n"] {
            assert_eq!(PaneInfo::parse(text, "fixture").map(|info| info.identity()), Ok(None), "{text:?}");
        }
        assert!(PaneInfo::parse("%3\tfixture\t80\t24\t0\t0\t0\t1794329077\n", "fixture").is_err());
        assert!(PaneInfo::parse("%3\toutra\t80\t24\t0\t0\t0\t1794329077\t1042814\n", "fixture").is_err());
    }

    #[test]
    fn split_utf8_across_output_notifications_is_preserved() {
        let mut parser = ControlParser::with_shadow();
        let mut payload = Vec::new();
        // `á` (0xC3 0xA1) partido entre duas linhas `%extended-output`, como o tmux faz em chunks de PTY.
        payload.extend_from_slice(b"%extended-output %0 0 : ol");
        payload.push(0xc3);
        payload.push(b'\n');
        payload.extend_from_slice(b"%extended-output %0 0 : ");
        payload.push(0xa1);
        payload.extend_from_slice(b" mundo\n");

        let events = parser.push(&payload).expect("UTF-8 partido em %extended-output não pode derrubar o parser");
        let mut shadow = ShadowScreen::new(40, 4, DEFAULT_SCROLLBACK);
        for event in events {
            if let ControlEvent::Output { pane, bytes } = event {
                assert_eq!(pane, "%0");
                shadow.feed(&bytes);
            }
        }
        assert!(shadow.render(0, false, false).contains("olá mundo"));
    }

    #[test]
    fn session_window_changed_and_extended_pane_modes_are_parsed() {
        let mut parser = ControlParser::with_shadow();
        let events = parser.push(b"%session-window-changed $1 @2\n").unwrap();
        assert_eq!(events, vec![ControlEvent::Notice("session-window-changed".into())]);

        let extended = PaneInfo::parse("%3\tfixture\t80\t24\t80\t5\t0\t1794329077\t1042814\t1\t2\t10\t1\t0\n", "fixture").unwrap();
        assert_eq!(extended.cursor_x, 80);
        assert_eq!(extended.modes, SeedModes { origin: true, scroll_region: Some((2, 10)), insert: true, wrap: false });
    }
}
