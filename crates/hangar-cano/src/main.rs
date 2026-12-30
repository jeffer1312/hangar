//! Cano: dono do processo de uma sessão sem terminal (claude stream-json ou app-server do Codex),
//! separado do backend. Port de `backend/app/adapters/claude_headless/cano.py`, mesmo contrato:
//! sobe o filho, segura stdin/stdout dele e escuta num socket local; o backend conecta,
//! desconecta e reconecta, e quem chega recebe o snapshot do que está em aberto.
//!
//! Uso: hangar-cano --escuta unix:/x.sock|tcp:127.0.0.1:PORT [--token T] [--log F] [--cwd D] -- argv...

mod protocol;
mod stderr_text;

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::{ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, Command};
use tokio::sync::{Notify, mpsc, watch};

use protocol::Tracker;

enum Frame {
    Line(Vec<u8>),
    /// Linha acima do teto, já consumida até o `\n` sem ser guardada.
    Oversized,
}

const REUSE_BUF_CAP: usize = 64 * 1024;
/// Começo guardado da linha acima do teto: basta para saber a que pedido ela respondia.
const OVERSIZED_HEAD: usize = 512;

async fn read_frame<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R, limit: usize) -> io::Result<Option<Frame>> {
    let mut frame = Vec::new();
    match read_frame_into(reader, &mut frame, limit).await? {
        None => Ok(None),
        Some(ReadResult::Line) => Ok(Some(Frame::Line(frame))),
        Some(ReadResult::Oversized(_)) => Ok(Some(Frame::Oversized)),
    }
}

enum ReadResult {
    Line,
    /// O tamanho da linha pulada; o buffer fica só com o começo dela.
    Oversized(usize),
}

async fn read_frame_into<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    frame: &mut Vec<u8>,
    limit: usize,
) -> io::Result<Option<ReadResult>> {
    frame.clear();
    if frame.capacity() > REUSE_BUF_CAP {
        frame.shrink_to(REUSE_BUF_CAP);
    }
    let mut skipped: Option<usize> = None;
    loop {
        let bytes = reader.fill_buf().await?;
        if bytes.is_empty() { return Ok(skipped.map(ReadResult::Oversized)); }
        let end = bytes.iter().position(|b| *b == b'\n');
        let take = end.map_or(bytes.len(), |n| n + 1);
        if let Some(size) = skipped.as_mut() {
            *size += take;
        } else if frame.len() + take > limit + 1 {
            skipped = Some(frame.len() + take);
            let missing = OVERSIZED_HEAD.saturating_sub(frame.len()).min(take);
            frame.extend_from_slice(&bytes[..missing]);
            frame.truncate(OVERSIZED_HEAD);
            frame.shrink_to(REUSE_BUF_CAP);
        } else {
            frame.extend_from_slice(&bytes[..take]);
        }
        reader.consume(take);
        if end.is_some() {
            return Ok(Some(match skipped { Some(size) => ReadResult::Oversized(size - 1), None => ReadResult::Line }));
        }
    }
}

const QUEUE_LIMIT: usize = 5000; // cano.py:43
const STDERR_TAIL: usize = 20; // cano.py:52
const TOKEN_DEADLINE: Duration = Duration::from_secs(10); // cano.py:239
const EXIT_DEADLINE: Duration = Duration::from_secs(5); // cano.py:185
const LINGER: Duration = Duration::from_secs(60); // cano.py:33
// O rc sai com a cauda do stderr completa; filho que deixou um neto segurando o stderr não trava o rc.
const STDERR_GRACE: Duration = Duration::from_secs(1);
// Prazo máximo para o cliente novo esperar o lock do stdin antes de assumir o controle.
const STDIN_TAKEOVER_WAIT: Duration = Duration::from_millis(500);
// Folga total única para concluir uma escrita parcial já iniciada no pipe quando outro cliente toma o lugar.
const STDIN_PARTIAL_GRACE: Duration = Duration::from_millis(200);
// Teto rígido mesmo para frames críticos: evita crescimento sem freio se o cliente travar sem ler.
const CRITICAL_QUEUE_LIMIT: usize = QUEUE_LIMIT * 4;

// ── log (cano.py:58) ───────────────────────────────────────────────────────────────────────

static LOG: OnceLock<Mutex<Box<dyn Write + Send>>> = OnceLock::new();

fn init_log(path: Option<&OsStr>) -> io::Result<()> {
    let sink: Box<dyn Write + Send> = match path {
        Some(p) => Box::new(std::fs::OpenOptions::new().create(true).append(true).open(p)?),
        None => Box::new(io::stderr()),
    };
    let _ = LOG.set(Mutex::new(sink));
    Ok(())
}

fn log(msg: &str) {
    let Some(sink) = LOG.get() else { return };
    let mut w = sink.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(w, "{} {msg}", chrono::Local::now().format("%H:%M:%S"));
    let _ = w.flush();
}

// ── argumentos (cano.py:372-382) ───────────────────────────────────────────────────────────

#[derive(Debug, PartialEq)]
struct Args {
    listen: String,
    token: Option<String>,
    log: Option<OsString>,
    cwd: Option<OsString>,
    argv: Vec<OsString>,
}

/// Como o argparse com `REMAINDER`: o comando começa no `--` ou no primeiro posicional.
fn parse_args(raw: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let (mut listen, mut token, mut log, mut cwd) = (None, None, None, None);
    let mut argv = Vec::new();
    let mut it = raw.into_iter();
    while let Some(arg) = it.next() {
        let Some(s) = arg.to_str() else {
            argv.push(arg);
            argv.extend(it);
            break;
        };
        if s == "--" {
            argv.extend(it);
            break;
        }
        if !s.starts_with("--") {
            argv.push(arg);
            argv.extend(it);
            break;
        }
        let (name, inline) = match s.split_once('=') {
            Some((n, v)) => (n.to_owned(), Some(OsString::from(v))),
            None => (s.to_owned(), None),
        };
        let slot = match name.as_str() {
            "--escuta" => &mut listen,
            "--token" => &mut token,
            "--log" => &mut log,
            "--cwd" => &mut cwd,
            _ => return Err(format!("opção desconhecida: {name}")),
        };
        let value = match inline {
            Some(v) => v,
            None => it.next().ok_or_else(|| format!("{name} pede um valor"))?,
        };
        *slot = Some(value);
    }
    let text = |v: Option<OsString>, name: &str| -> Result<Option<String>, String> {
        v.map(|v| v.into_string().map_err(|_| format!("{name} não é UTF-8"))).transpose()
    };
    let listen = text(listen, "--escuta")?.ok_or("faltou --escuta")?;
    let token = text(token, "--token")?;
    if argv.is_empty() {
        return Err("faltou o comando do claude depois de --".to_owned());
    }
    Ok(Args { listen, token, log, cwd, argv })
}

// ── estado compartilhado (cano.py:37-54) ───────────────────────────────────────────────────

enum Out {
    /// Linha já terminada em `\n`, pronta para uma única escrita no socket.
    Line(Vec<u8>),
    Exit(String),
}

struct Client {
    id: u64,
    tx: mpsc::UnboundedSender<Out>,
    queued: Arc<AtomicUsize>,
    full_warned: bool,
    // Sinalizado antes do takeover para interromper leitura ou escrita travada no stdin do cliente antigo.
    cancel: watch::Sender<bool>,
    // Cair do estado (troca ou saída) derruba leitor e escritor dele: os dois esperam este canal fechar.
    _alive: watch::Sender<()>,
}

#[derive(Default)]
struct State {
    tracker: Tracker,
    stderr_tail: VecDeque<String>,
    exited: Option<i64>,
    exit_delivered: bool,
    client: Option<Client>,
    next_client: u64,
}

impl State {
    /// `cano.py:162`. Só enfileira; quem escreve no socket é a tarefa do cliente. Sem cliente, a
    /// linha é descartada: o snapshot carrega o que importa. Quando a fila enche, apenas frames
    /// descartáveis (deltas de streaming) são descartados primeiro; frames críticos têm folga maior.
    /// `build` só roda quando há cliente com folga na fila, evitando serialização desperdiçada.
    fn send_bytes(&mut self, droppable: bool, build: impl FnOnce() -> Vec<u8>) {
        let Some(c) = self.client.as_mut() else { return };
        let limit = if droppable { QUEUE_LIMIT } else { CRITICAL_QUEUE_LIMIT };
        if c.queued.load(Ordering::Relaxed) >= limit {
            if !c.full_warned {
                c.full_warned = true;
                log(if droppable {
                    "fila de saída cheia: cliente não lê; descartando deltas"
                } else {
                    "fila de saída crítica cheia: cliente não lê; descartando"
                });
            }
            return;
        }
        let payload = build();
        c.queued.fetch_add(1, Ordering::Relaxed);
        let _ = c.tx.send(Out::Line(payload));
    }

    fn send(&mut self, mut line: String, droppable: bool) {
        self.send_bytes(droppable, move || {
            line.push('\n');
            line.into_bytes()
        });
    }
}

type StdinPipe = Box<dyn AsyncWrite + Unpin + Send>;

struct PendingTail {
    remaining: Vec<u8>,
    /// Linha original e revisão do filho quando começou, para o `Tracker` observá-la exatamente uma vez
    /// somente depois que toda a cauda terminar de drenar no pipe.
    line: String,
    before_revision: u64,
}

struct StdinState {
    pipe: StdinPipe,
    /// Resto de uma linha NDJSON interrompida no meio durante takeover: precisa drenar antes de novo frame.
    pending_tail: Option<PendingTail>,
}

impl StdinState {
    fn new(pipe: StdinPipe) -> Self {
        Self { pipe, pending_tail: None }
    }
}

struct Inner {
    state: Mutex<State>,
    stdin: tokio::sync::Mutex<Option<StdinState>>,
    delivered: Notify,
    token: Option<String>,
    pid: u32,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn drop_client_if(&self, id: u64) {
        let mut st = self.state();
        if st.client.as_ref().is_some_and(|c| c.id == id) {
            st.client = None;
        }
    }
}

/// `cano.py:176`. A saída vai atrás do que já estava na fila do cliente e tem 5 s para chegar;
/// sem cliente, fica para o snapshot de quem chegar.
fn send_exit(st: &mut State, inner: &Arc<Inner>) {
    let Some(c) = st.client.as_ref() else { return };
    if c.tx.send(Out::Exit(protocol::exit_line(st.exited, &st.stderr_tail))).is_err() {
        return;
    }
    let (id, inner) = (c.id, inner.clone());
    tokio::spawn(async move {
        tokio::time::sleep(EXIT_DEADLINE).await;
        let mut st = inner.state();
        if !st.exit_delivered && st.client.as_ref().is_some_and(|c| c.id == id) {
            st.client = None;
        }
    });
}

// ── filho (cano.py:67-101) ─────────────────────────────────────────────────────────────────

async fn pump_stdout<R: AsyncRead + Unpin>(
    inner: Arc<Inner>,
    out: R,
    stderr_task: tokio::task::JoinHandle<()>,
    mut rc: watch::Receiver<Option<i64>>,
) {
    let mut r = BufReader::new(out);
    let mut buf = Vec::new();
    loop {
        match read_frame_into(&mut r, &mut buf, protocol::MAX_FRAME).await {
            Ok(None) => break,
            Ok(Some(ReadResult::Line)) => {}
            // O eco de um tool_result enorme (`--replay-user-messages`) passa do teto: só ele se perde.
            Ok(Some(ReadResult::Oversized(size))) => {
                log(&format!("linha do claude acima do teto pulada: {size} bytes"));
                if let Some(reply) = protocol::oversized_reply(&buf, size) {
                    let mut st = inner.state();
                    st.tracker.observe_child(&reply);
                    st.send_bytes(false, || protocol::output_line(&reply));
                }
                continue;
            }
            Err(e) => {
                // A falha é da ponte, não da sessão: o Claude segue vivo; o motivo vai ao log e ao servidor.
                let reason = format!("leitura do stdout do claude falhou: {e}");
                log(&reason);
                push_stderr(&mut inner.state(), &reason);
                break;
            }
        }
        let text = String::from_utf8_lossy(&buf);
        let line = text.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        let mut st = inner.state();
        let droppable = st.tracker.observe_child(line);
        st.send_bytes(droppable, || protocol::output_line(line));
    }
    let code = rc.wait_for(Option::is_some).await.ok().and_then(|v| *v).unwrap_or(-1);
    let _ = tokio::time::timeout(STDERR_GRACE, stderr_task).await;
    let mut st = inner.state();
    st.exited = Some(code);
    st.tracker.turn_open = false;
    log(&format!("claude saiu rc={code}"));
    send_exit(&mut st, &inner);
}

async fn pump_stderr(inner: Arc<Inner>, err: ChildStderr) {
    let mut r = BufReader::new(err);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = stderr_text::stderr_text(&buf);
        let line = text.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        push_stderr(&mut inner.state(), line);
    }
}

fn push_stderr(st: &mut State, line: &str) {
    if st.stderr_tail.len() == STDERR_TAIL {
        st.stderr_tail.pop_front();
    }
    st.stderr_tail.push_back(line.to_owned());
    st.send(protocol::stderr_line(line), false);
}

/// Código de saída como o `Popen.returncode`: sinal vira negativo, e no Windows o DWORD fica sem sinal.
fn exit_code(status: std::process::ExitStatus) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return -i64::from(sig);
        }
    }
    #[cfg(windows)]
    if let Some(c) = status.code() {
        return i64::from(c as u32);
    }
    status.code().map(i64::from).unwrap_or(-1)
}

// ── cliente (cano.py:192-292) ──────────────────────────────────────────────────────────────

async fn serve_client<S>(inner: Arc<Inner>, stream: S)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (r, mut w) = tokio::io::split(stream);
    let mut r = BufReader::new(r);
    let Some(token) = &inner.token else { return };
    let header = match tokio::time::timeout(TOKEN_DEADLINE, read_frame(&mut r, 4096)).await {
        Ok(Ok(Some(Frame::Line(buf)))) => buf,
        _ => return,
    };
    let header = String::from_utf8_lossy(&header);
    let header = header.trim_end_matches(['\r', '\n']);
    let peeking = header.strip_prefix("peek ") == Some(token.as_str());
    if header != token && !peeking { return; }
    if peeking {
        let snapshot = {
            let st = inner.state();
            st.tracker.snapshot(inner.pid, &st.stderr_tail, st.exited)
        };
        if snapshot.len() <= protocol::MAX_FRAME { let _ = write_line(&mut w, &snapshot).await; }
        let _ = w.shutdown().await;
        return;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let (alive_tx, alive_rx) = watch::channel(());
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let queued = Arc::new(AtomicUsize::new(0));
    // Sinaliza o cliente antigo antes de esperar o stdin: evita deadlock se ele estiver travado em pipe.write().
    if let Some(previous) = inner.state().client.as_ref() {
        let _ = previous.cancel.send(true);
    }
    // O snapshot da transferência inclui toda escrita antiga já terminada no filho; o teto impede deadlock.
    let stdin_guard = tokio::time::timeout(STDIN_TAKEOVER_WAIT, inner.stdin.lock()).await.ok();
    let claimed = {
        let mut st = inner.state();
        let snapshot = st.tracker.snapshot(inner.pid, &st.stderr_tail, st.exited);
        if snapshot.len() > protocol::MAX_FRAME {
            None
        } else {
            st.next_client += 1;
            let id = st.next_client;
            st.client = Some(Client { id, tx, queued: queued.clone(), full_warned: false, cancel: cancel_tx, _alive: alive_tx });
            if st.exited.is_some() { send_exit(&mut st, &inner); }
            Some((id, snapshot))
        }
    };
    drop(stdin_guard);
    let Some((id, snapshot)) = claimed else { return };
    log("cliente conectado");
    tokio::spawn(write_client(inner.clone(), id, w, snapshot, rx, queued, alive_rx.clone()));
    read_client(&inner, id, r, alive_rx, cancel_rx).await;
    inner.drop_client_if(id);
    log("cliente saiu");
}

async fn write_client<W: AsyncWrite + Unpin>(
    inner: Arc<Inner>,
    id: u64,
    mut w: W,
    snapshot: String,
    mut rx: mpsc::UnboundedReceiver<Out>,
    queued: Arc<AtomicUsize>,
    mut alive: watch::Receiver<()>,
) {
    let work = async {
        write_line(&mut w, &snapshot).await?;
        while let Some(out) = rx.recv().await {
            match out {
                Out::Line(bytes) => {
                    queued.fetch_sub(1, Ordering::Relaxed);
                    w.write_all(&bytes).await?;
                }
                Out::Exit(line) => {
                    write_line(&mut w, &line).await?;
                    inner.state().exit_delivered = true;
                    inner.delivered.notify_one();
                }
            }
        }
        Ok::<(), io::Error>(())
    };
    let failed = tokio::select! {
        r = work => r.is_err(),
        _ = alive.changed() => false,
    };
    if failed {
        inner.drop_client_if(id);
    }
    let _ = w.shutdown().await;
}

async fn write_line<W: AsyncWrite + Unpin>(w: &mut W, line: &str) -> io::Result<()> {
    let mut bytes = Vec::with_capacity(line.len() + 1);
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    w.write_all(&bytes).await
}

async fn wait_cancel(cancel: &mut watch::Receiver<bool>) {
    if *cancel.borrow() { return; }
    let _ = cancel.wait_for(|cancelled| *cancelled).await;
}

/// Prazo único de `STDIN_PARTIAL_GRACE` contado uma vez a partir do momento em que `cancel` dispara.
async fn wait_grace(cancel: &mut watch::Receiver<bool>, deadline: &mut Option<tokio::time::Instant>) {
    if let Some(until) = *deadline {
        tokio::time::sleep_until(until).await;
        return;
    }
    wait_cancel(cancel).await;
    let until = tokio::time::Instant::now() + STDIN_PARTIAL_GRACE;
    *deadline = Some(until);
    tokio::time::sleep_until(until).await;
}

/// Escreve uma linha NDJSON completa no `stdin` do filho preservando integridade do framing:
/// - No Unix (fd não bloqueante), cancelar com `written == 0` garante `not_written`; uma escrita parcial
///   interrompida guarda o restante em `pending_tail` para drenar antes de qualquer próximo frame.
/// - No Windows (`Blocking<File>`), dropar `write` não cancela o `WriteFile` em thread de fundo, então
///   uma interrupção após o primeiro poll invalida o pipe e devolve `unknown` (nunca `not_written`).
async fn write_stdin_frame(
    stdin: &mut Option<StdinState>,
    bytes: &[u8],
    line: &str,
    before_revision: u64,
    cancel: &mut watch::Receiver<bool>,
) -> (&'static str, Option<(String, u64)>) {
    let Some(state) = stdin.as_mut() else { return ("not_written", None) };
    let mut grace_deadline: Option<tokio::time::Instant> = None;
    let mut completed_tail: Option<(String, u64)> = None;

    // Se um takeover anterior interrompeu uma linha pela metade, drena a cauda antes de iniciar outro JSON.
    if let Some(mut tail) = state.pending_tail.take() {
        let mut tail_written = 0usize;
        while tail_written < tail.remaining.len() {
            let step = tokio::select! {
                biased;
                r = state.pipe.write(&tail.remaining[tail_written..]) => r,
                _ = wait_grace(cancel, &mut grace_deadline) => {
                    tail.remaining = tail.remaining[tail_written..].to_vec();
                    state.pending_tail = Some(tail);
                    return ("not_written", None);
                }
            };
            match step {
                Ok(0) | Err(_) => {
                    tail.remaining = tail.remaining[tail_written..].to_vec();
                    state.pending_tail = Some(tail);
                    return ("not_written", None);
                }
                Ok(n) => tail_written += n,
            }
        }
        completed_tail = Some((tail.line, tail.before_revision));
    }

    #[cfg(unix)]
    {
        let mut written = 0usize;
        while written < bytes.len() {
            let step = if written == 0 {
                tokio::select! {
                    biased;
                    _ = wait_cancel(cancel) => return ("not_written", completed_tail),
                    r = state.pipe.write(&bytes[written..]) => r,
                }
            } else {
                tokio::select! {
                    biased;
                    r = state.pipe.write(&bytes[written..]) => r,
                    _ = wait_grace(cancel, &mut grace_deadline) => {
                        state.pending_tail = Some(PendingTail {
                            remaining: bytes[written..].to_vec(),
                            line: line.to_owned(),
                            before_revision,
                        });
                        return ("unknown", completed_tail);
                    }
                }
            };
            match step {
                Ok(0) | Err(_) => {
                    if written == 0 { return ("not_written", completed_tail); }
                    state.pending_tail = Some(PendingTail {
                        remaining: bytes[written..].to_vec(),
                        line: line.to_owned(),
                        before_revision,
                    });
                    return ("unknown", completed_tail);
                }
                Ok(n) => written += n,
            }
        }
        let outcome = tokio::select! {
            biased;
            r = state.pipe.flush() => if r.is_ok() { "written" } else { "unknown" },
            _ = wait_grace(cancel, &mut grace_deadline) => "unknown",
        };
        (outcome, completed_tail)
    }

    #[cfg(not(unix))]
    {
        let _ = (line, before_revision);
        if *cancel.borrow() { return ("not_written", completed_tail); }
        let mut written = 0usize;
        let mut polled = false;
        while written < bytes.len() {
            polled = true;
            let step = tokio::select! {
                biased;
                r = state.pipe.write(&bytes[written..]) => r,
                _ = wait_grace(cancel, &mut grace_deadline) => {
                    *stdin = None;
                    return ("unknown", completed_tail);
                }
            };
            match step {
                Ok(0) | Err(_) => {
                    if !polled || written == 0 { return ("not_written", completed_tail); }
                    *stdin = None;
                    return ("unknown", completed_tail);
                }
                Ok(n) => written += n,
            }
        }
        let outcome = tokio::select! {
            biased;
            r = state.pipe.flush() => if r.is_ok() { "written" } else { "unknown" },
            _ = wait_grace(cancel, &mut grace_deadline) => {
                *stdin = None;
                "unknown"
            }
        };
        (outcome, completed_tail)
    }
}

async fn read_client<R: AsyncRead + Unpin>(
    inner: &Inner,
    id: u64,
    mut r: BufReader<R>,
    mut alive: watch::Receiver<()>,
    mut cancel: watch::Receiver<bool>,
) {
    loop {
        let read = tokio::select! {
            r = read_frame(&mut r, protocol::MAX_ENVELOPE) => r,
            _ = alive.changed() => return,
            _ = wait_cancel(&mut cancel) => return,
        };
        // Envelope acima do teto derruba o cliente, como antes: o servidor nunca manda um.
        let buf = match read { Ok(Some(Frame::Line(buf))) => buf, _ => return };
        let Ok(envelope) = serde_json::from_slice::<serde_json::Value>(&buf) else { continue };
        if !envelope.is_object() { continue; }
        let (line, operation) = if envelope["type"] == "cano_input" {
            let (Some(frame), Some(op)) = (envelope["frame"].as_str(), envelope["operation_id"].as_str()) else { continue };
            (frame.to_owned(), Some(op.to_owned()))
        } else {
            (String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_owned(), None)
        };
        if line.len() > protocol::MAX_FRAME || line.contains(['\r', '\n'])
            || !serde_json::from_str::<serde_json::Value>(&line).is_ok_and(|v| v.is_object()) {
            continue;
        }
        let mut stdin = tokio::select! {
            biased;
            _ = alive.changed() => return,
            _ = wait_cancel(&mut cancel) => return,
            guard = inner.stdin.lock() => guard,
        };
        if *cancel.borrow() || !inner.state().client.as_ref().is_some_and(|c| c.id == id) { return; }
        let before = inner.state().tracker.child_revision;
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let (outcome, completed_tail) = if inner.state().exited.is_some() || stdin.is_none() {
            ("not_written", None)
        } else {
            write_stdin_frame(&mut stdin, &bytes, &line, before, &mut cancel).await
        };
        let mut st = inner.state();
        if let Some((tail_line, tail_before)) = completed_tail {
            st.tracker.observe_client(&tail_line);
            if st.tracker.result_revision > tail_before { st.tracker.turn_open = false; }
        }
        if outcome == "written" {
            st.tracker.observe_client(&line);
            if st.tracker.result_revision > before { st.tracker.turn_open = false; }
        }
        else { log("stdin do filho sem confirmação de escrita"); }
        if let Some(operation_id) = operation && st.client.as_ref().is_some_and(|c| c.id == id) {
            st.send_bytes(false, || protocol::input_ack_line(&operation_id, outcome));
        }
    }
}

// ── escuta (cano.py:294-312) ───────────────────────────────────────────────────────────────

enum Listener {
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
    Tcp(tokio::net::TcpListener),
}

fn listen(spec: &str) -> io::Result<Listener> {
    if let Some(path) = spec.strip_prefix("unix:") {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            let sock = tokio::net::UnixSocket::new_stream()?;
            sock.bind(path)?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            return Ok(Listener::Unix(sock.listen(2)?));
        }
        #[cfg(not(unix))]
        return Err(io::Error::new(io::ErrorKind::Unsupported, format!("socket unix indisponível: {path}")));
    }
    // Como o cano.py: o que não é unix: é tcp:host:porta.
    let rest = spec.get(4..).unwrap_or("");
    let (host, port) = rest
        .rsplit_once(':')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "endereço sem porta"))?;
    let port: u16 = port.parse().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "porta inválida"))?;
    let addr = std::net::ToSocketAddrs::to_socket_addrs(&(host, port))?
        .find(|a| a.is_ipv4())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "host sem IPv4"))?;
    let sock = tokio::net::TcpSocket::new_v4()?;
    sock.set_reuseaddr(true)?;
    sock.bind(addr)?;
    Ok(Listener::Tcp(sock.listen(2)?))
}

/// Desliga Nagle no socket TCP aceito, para não atrasar quadros pequenos com Delayed ACK.
fn configure_tcp_stream(stream: &tokio::net::TcpStream) {
    if let Err(e) = stream.set_nodelay(true) {
        log(&format!("TCP_NODELAY falhou no socket aceito: {e}"));
    }
}

/// Uma tarefa por cliente: em série, quem chega só recebe o snapshot quando o ligado sai, e o
/// backend que não recebe snapshot a tempo mata o cano como mudo.
async fn accept_loop(listener: Listener, inner: Arc<Inner>) {
    loop {
        let accepted = match &listener {
            #[cfg(unix)]
            Listener::Unix(l) => l.accept().await.map(|(s, _)| {
                tokio::spawn(serve_client(inner.clone(), s));
            }),
            Listener::Tcp(l) => l.accept().await.map(|(s, _)| {
                configure_tcp_stream(&s);
                tokio::spawn(serve_client(inner.clone(), s));
            }),
        };
        if let Err(e) = accepted {
            log(&format!("accept falhou, parei de escutar: {e}"));
            return;
        }
    }
}

fn remove_socket(spec: &str) {
    if let Some(path) = spec.strip_prefix("unix:") {
        let _ = std::fs::remove_file(path);
    }
}

// ── ciclo de vida (cano.py:314-420) ────────────────────────────────────────────────────────

/// SIGTERM do backend (encerrar sessão): derruba o filho e não deixa socket velho.
#[cfg(unix)]
fn watch_sigterm(inner: Arc<Inner>, rc: watch::Receiver<Option<i64>>, spec: String) {
    use tokio::signal::unix::{SignalKind, signal};
    let mut sig = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(e) => {
            log(&format!("sem tratador de SIGTERM: {e}"));
            return;
        }
    };
    tokio::spawn(async move {
        sig.recv().await;
        log(&format!("sinal {}: encerrando", libc::SIGTERM));
        // rc ainda vazio = filho não foi colhido, então o pid ainda é dele.
        if rc.borrow().is_none() {
            // SAFETY: kill(2) com pid e sinal válidos.
            unsafe { libc::kill(inner.pid as libc::pid_t, libc::SIGTERM) };
        }
        remove_socket(&spec);
        std::process::exit(0);
    });
}

async fn run(args: Args) -> i32 {
    if args.token.as_deref().is_none_or(str::is_empty) {
        log("token obrigatório para o cano v2");
        return 2;
    }
    // ANTES de subir o filho: escuta que falha (caminho unix > 107 bytes, porta ocupada) derruba o
    // cano com log e código de saída, nunca deixa um filho órfão sem porta.
    let listener = match listen(&args.listen) {
        Ok(l) => l,
        Err(e) => {
            log(&format!("não consegui escutar em {}: {e}", args.listen));
            return 1;
        }
    };
    // Mesmo grupo de processos que o cano: matar o grupo do cano mata os dois.
    let mut cmd = Command::new(&args.argv[0]);
    cmd.args(&args.argv[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(cwd) = &args.cwd {
        cmd.current_dir(cwd);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log(&format!("claude não subiu: {e}"));
            drop(listener);
            remove_socket(&args.listen);
            return 1;
        }
    };
    let pid = child.id().unwrap_or(0);
    let stdout = child.stdout.take().expect("stdout em pipe");
    let stderr = child.stderr.take().expect("stderr em pipe");
    let inner = Arc::new(Inner {
        state: Mutex::new(State::default()),
        stdin: tokio::sync::Mutex::new(child.stdin.take().map(|s| StdinState::new(Box::new(s)))),
        delivered: Notify::new(),
        token: args.token.clone(),
        pid,
    });
    let (rc_tx, rc_rx) = watch::channel(None);
    tokio::spawn(async move {
        let code = match child.wait().await {
            Ok(status) => exit_code(status),
            Err(e) => {
                log(&format!("espera do claude falhou: {e}"));
                -1
            }
        };
        let _ = rc_tx.send(Some(code));
    });
    let stderr_task = tokio::spawn(pump_stderr(inner.clone(), stderr));
    tokio::spawn(pump_stdout(inner.clone(), stdout, stderr_task, rc_rx.clone()));
    log(&format!("claude pid={pid}"));
    tokio::spawn(accept_loop(listener, inner.clone()));
    #[cfg(unix)]
    watch_sigterm(inner.clone(), rc_rx.clone(), args.listen.clone());

    // Vive enquanto o filho viver; depois espera um cliente levar o rc (ou desiste).
    let mut rc = rc_rx;
    let _ = rc.wait_for(Option::is_some).await;
    let _ = tokio::time::timeout(LINGER, inner.delivered.notified()).await;
    remove_socket(&args.listen);
    0
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("cano: {msg}");
            return ExitCode::from(2);
        }
    };
    if let Err(e) = init_log(args.log.as_deref()) {
        eprintln!("cano: não abri o log: {e}");
        return ExitCode::from(1);
    }
    // O stderr do cano é DEVNULL: sem isto, pânico numa tarefa sumia sem rastro.
    std::panic::set_hook(Box::new(|info| log(&format!("tarefa estourou: {info}"))));
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            log(&format!("runtime não subiu: {e}"));
            return ExitCode::from(1);
        }
    };
    let code = rt.block_on(run(args));
    // Sai na hora: tarefa presa em leitura de socket não segura o processo.
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Result<Args, String> {
        parse_args(v.iter().map(OsString::from))
    }

    #[test]
    fn parses_the_backend_command_line() {
        let a = args(&["--escuta", "unix:/x.sock", "--log", "/l", "--cwd", "/c", "--token", "t", "--", "claude", "--", "x"])
            .unwrap();
        assert_eq!(a.listen, "unix:/x.sock");
        assert_eq!(a.token.as_deref(), Some("t"));
        assert_eq!(a.log, Some(OsString::from("/l")));
        assert_eq!(a.cwd, Some(OsString::from("/c")));
        assert_eq!(a.argv, ["claude", "--", "x"].map(OsString::from));
    }

    #[test]
    fn remainder_starts_at_first_positional_and_accepts_equals() {
        let a = args(&["--escuta=tcp:127.0.0.1:1", "claude", "--log", "z"]).unwrap();
        assert_eq!(a.listen, "tcp:127.0.0.1:1");
        assert_eq!(a.log, None);
        assert_eq!(a.argv, ["claude", "--log", "z"].map(OsString::from));
    }

    struct Broken;
    impl AsyncRead for Broken {
        fn poll_read(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>, _: &mut tokio::io::ReadBuf<'_>)
            -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Err(io::Error::other("pipe quebrado")))
        }
    }

    #[tokio::test]
    async fn a_stdout_read_error_reaches_the_server_without_killing_the_child() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (alive, _) = watch::channel(());
        let (cancel, _) = watch::channel(false);
        let mut state = State::default();
        state.client = Some(Client { id: 1, tx, queued: Arc::new(AtomicUsize::new(0)), full_warned: false, cancel, _alive: alive });
        let inner = Arc::new(Inner { state: Mutex::new(state), stdin: tokio::sync::Mutex::new(None),
            delivered: Notify::new(), token: None, pid: 0 });
        let (rc_tx, rc_rx) = watch::channel(None);
        tokio::spawn(pump_stdout(inner, Broken, tokio::spawn(async {}), rc_rx));
        let wait = Duration::from_secs(5);
        let Some(Out::Line(line)) = tokio::time::timeout(wait, rx.recv()).await.unwrap() else { panic!("sem aviso") };
        let line: serde_json::Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(line["type"], "cano_stderr");
        assert!(line["linha"].as_str().unwrap().contains("pipe quebrado"), "{line}");
        rc_tx.send(Some(-9)).unwrap();
        let Some(Out::Exit(exit)) = tokio::time::timeout(wait, rx.recv()).await.unwrap() else { panic!("sem cano_saiu") };
        let exit: serde_json::Value = serde_json::from_str(&exit).unwrap();
        assert_eq!(exit["rc"], -9);
        assert!(exit["stderr_tail"][0].as_str().unwrap().contains("pipe quebrado"), "{exit}");
    }

    #[tokio::test]
    async fn an_oversized_reply_reaches_the_server_as_an_error_and_other_lines_are_only_skipped() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (alive, _) = watch::channel(());
        let (cancel, _) = watch::channel(false);
        let mut state = State::default();
        state.client = Some(Client { id: 1, tx, queued: Arc::new(AtomicUsize::new(0)), full_warned: false, cancel, _alive: alive });
        let inner = Arc::new(Inner { state: Mutex::new(state), stdin: tokio::sync::Mutex::new(None),
            delivered: Notify::new(), token: None, pid: 0 });
        let pad = "x".repeat(protocol::MAX_FRAME);
        let out = format!("{{\"type\":\"user\",\"x\":\"{pad}\"}}\n{{\"id\":\"hangar:1:2\",\"result\":{{\"x\":\"{pad}\"}}}}\n{{\"id\":3,\"result\":{{}}}}\n");
        let (rc_tx, rc_rx) = watch::channel(None);
        tokio::spawn(pump_stdout(inner, io::Cursor::new(out.into_bytes()), tokio::spawn(async {}), rc_rx));
        let mut frames = Vec::new();
        for _ in 0..2 {
            let Some(Out::Line(line)) = tokio::time::timeout(Duration::from_secs(30), rx.recv()).await.unwrap() else { panic!("sem linha") };
            let line: serde_json::Value = serde_json::from_slice(&line).unwrap();
            frames.push(serde_json::from_str::<serde_json::Value>(line["frame"].as_str().unwrap()).unwrap());
        }
        assert_eq!(frames[0]["id"], "hangar:1:2");
        assert_eq!(frames[0]["error"]["data"]["reason"], "oversized_line");
        assert_eq!(frames[1], serde_json::json!({"id": 3, "result": {}}));
        rc_tx.send(Some(0)).unwrap();
    }

    #[test]
    fn missing_command_or_listen_is_an_error() {
        assert!(args(&["--escuta", "unix:/x"]).is_err());
        assert!(args(&["--escuta", "unix:/x", "--"]).is_err());
        assert!(args(&["--", "claude"]).is_err());
        assert!(args(&["--escuta", "unix:/x", "--outra", "v", "--", "claude"]).is_err());
    }

    #[tokio::test]
    async fn burst_of_stream_events_does_not_drop_critical_frames() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (alive, _) = watch::channel(());
        let (cancel, _) = watch::channel(false);
        let mut state = State::default();
        state.client = Some(Client {
            id: 1,
            tx,
            queued: Arc::new(AtomicUsize::new(0)),
            full_warned: false,
            cancel,
            _alive: alive,
        });
        let inner = Arc::new(Inner {
            state: Mutex::new(state),
            stdin: tokio::sync::Mutex::new(None),
            delivered: Notify::new(),
            token: None,
            pid: 0,
        });
        let (rc_tx, rc_rx) = watch::channel(None);
        let (mut child_out_tx, child_out_rx) = tokio::io::duplex(256 * 1024);
        let pump = tokio::spawn(pump_stdout(inner.clone(), child_out_rx, tokio::spawn(async {}), rc_rx));

        // Enche acima de QUEUE_LIMIT com stream_event descartáveis e envia frames críticos em seguida.
        let mut payload = String::new();
        for i in 0..(QUEUE_LIMIT + 40) {
            payload.push_str(&format!(
                "{{\"type\":\"stream_event\",\"event\":{{\"type\":\"content_block_delta\",\"delta\":{{\"type\":\"text_delta\",\"text\":\"{i}\"}}}}}}\n"
            ));
        }
        let critical_child_frames = [
            r#"{"type":"system","subtype":"init","session_id":"sid-1"}"#,
            r#"{"type":"stream_event","event":{"type":"message_start"}}"#,
            r#"{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":42}}}"#,
            r#"{"type":"command_lifecycle","command_uuid":"u-1","state":"started"}"#,
            r#"{"type":"user","isReplay":true,"uuid":"u-1","message":{"role":"user","content":"oi"}}"#,
            r#"{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash"}}"#,
            r#"{"type":"control_cancel_request","request_id":"req-1"}"#,
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"req-2","response":{}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false}"#,
        ];
        for line in critical_child_frames {
            payload.push_str(line);
            payload.push('\n');
        }
        let writer = tokio::spawn(async move {
            child_out_tx.write_all(payload.as_bytes()).await.unwrap();
            drop(child_out_tx);
        });
        writer.await.unwrap();
        // Também simula cano_input_ack chegando com a fila cheia.
        rc_tx.send(Some(0)).unwrap();
        tokio::time::timeout(Duration::from_secs(5), pump).await.unwrap().unwrap();
        {
            let mut st = inner.state();
            st.send(serde_json::json!({"type":"cano_input_ack","operation_id":"op-1","outcome":"written"}).to_string(), false);
        }

        let mut received = Vec::new();
        while let Ok(out) = rx.try_recv() {
            if let Out::Line(line) = out {
                received.push(String::from_utf8(line).unwrap());
            }
        }
        let has_child = |needle: &str| received.iter().any(|l| l.contains(needle));
        assert!(has_child("cano_input_ack"), "cano_input_ack não pode ser descartado com fila cheia");
        assert!(has_child(r#"\"type\":\"result\""#), "result não pode ser descartado com fila cheia");
        assert!(has_child(r#"\"type\":\"control_request\""#), "control_request não pode ser descartado");
        assert!(has_child(r#"\"type\":\"control_response\""#), "control_response não pode ser descartado");
        assert!(has_child(r#"\"type\":\"control_cancel_request\""#), "control_cancel_request não pode ser descartado");
        assert!(has_child(r#"\"type\":\"command_lifecycle\""#), "command_lifecycle não pode ser descartado");
        assert!(has_child(r#"\"isReplay\":true"#), "eco user não pode ser descartado");
        assert!(has_child(r#"\"subtype\":\"init\""#), "system/init não pode ser descartado");
        assert!(has_child(r#"\"message_start\""#), "stream_event message_start não pode ser descartado");
        assert!(has_child(r#"\"message_delta\""#), "stream_event message_delta não pode ser descartado");
        // Stream events excedentes (content_block_delta) foram realmente descartados.
        let delta_count = received.iter().filter(|l| l.contains(r#"\"content_block_delta\""#)).count();
        assert_eq!(delta_count, QUEUE_LIMIT, "exatamente QUEUE_LIMIT content_block_delta devem passar");
    }

    struct PartialThenStalledStdin {
        first_chunk: usize,
        entered_stall: Arc<Notify>,
        release: Arc<std::sync::atomic::AtomicBool>,
        notified: bool,
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl AsyncWrite for PartialThenStalledStdin {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<io::Result<usize>> {
            if self.first_chunk > 0 {
                let take = self.first_chunk.min(buf.len());
                self.first_chunk -= take;
                self.written.lock().unwrap().extend_from_slice(&buf[..take]);
                return std::task::Poll::Ready(Ok(take));
            }
            if !self.release.load(Ordering::Acquire) {
                if !self.notified {
                    self.notified = true;
                    self.entered_stall.notify_one();
                }
                return std::task::Poll::Pending;
            }
            self.written.lock().unwrap().extend_from_slice(buf);
            std::task::Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(self: std::pin::Pin<&mut Self>, _cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: std::pin::Pin<&mut Self>, _cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    /// Liga um cliente ao cano e devolve a tarefa, as duas pontas e o retrato recebido.
    async fn connect_client(inner: &Arc<Inner>) -> (
        tokio::task::JoinHandle<()>,
        BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        tokio::io::WriteHalf<tokio::io::DuplexStream>,
        Vec<u8>,
    ) {
        let (mut client, server) = tokio::io::duplex(4096);
        let task = tokio::spawn(serve_client(inner.clone(), server));
        client.write_all(b"tok\n").await.unwrap();
        let (reader, writer) = tokio::io::split(client);
        let mut reader = BufReader::new(reader);
        let snapshot = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut reader, protocol::MAX_FRAME))
            .await
            .expect("reconexão não pode dar deadlock com cliente antigo preso no stdin")
            .unwrap();
        let Some(Frame::Line(snapshot)) = snapshot else { panic!("cliente novo deve receber snapshot") };
        (task, reader, writer, snapshot)
    }

    #[tokio::test]
    async fn reconnect_does_not_deadlock_while_old_client_is_blocked_writing_stdin() {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let written = Arc::new(Mutex::new(Vec::new()));
        let stalled = PartialThenStalledStdin {
            first_chunk: 0,
            entered_stall: entered.clone(),
            release: release.clone(),
            notified: false,
            written: written.clone(),
        };
        let inner = Arc::new(Inner {
            state: Mutex::new(State::default()),
            stdin: tokio::sync::Mutex::new(Some(StdinState::new(Box::new(stalled)))),
            delivered: Notify::new(),
            token: Some("tok".into()),
            pid: 42,
        });

        // Cliente 1 conecta, lê snapshot e dispara uma escrita que trava no stdin.
        let (t1, c1_r, mut c1_w, _) = connect_client(&inner).await;
        let cmd = serde_json::json!({"type":"cano_input","operation_id":"op-stuck","frame":"{\"type\":\"user\"}"});
        c1_w.write_all(format!("{cmd}\n").as_bytes()).await.unwrap();
        // Aguarda sinal determinístico de que cliente 1 está segurando inner.stdin dentro de poll_write.
        tokio::time::timeout(Duration::from_secs(5), entered.notified()).await.unwrap();

        // Cliente 2 reconecta: deve receber o snapshot sem deadlock e assumir o stdin limpo.
        let (t2, mut c2_r, mut c2_w, _) = connect_client(&inner).await;

        // Libera o pipe para o cliente 2 e valida o comportamento por plataforma:
        // - Unix: o lock foi solto com 0 bytes escritos e o cliente 2 escreve normalmente (`written`).
        // - Windows: a interrupção de escrita já iniciada em Blocking<File> invalida o pipe (`not_written`).
        release.store(true, Ordering::Release);
        let cmd2 = serde_json::json!({"type":"cano_input","operation_id":"op-new","frame":"{\"type\":\"user\",\"ok\":true}"});
        c2_w.write_all(format!("{cmd2}\n").as_bytes()).await.unwrap();
        let ack = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut c2_r, protocol::MAX_FRAME))
            .await.unwrap().unwrap();
        let Some(Frame::Line(ack_bytes)) = ack else { panic!("esperava cano_input_ack") };
        let ack_json: serde_json::Value = serde_json::from_slice(&ack_bytes).unwrap();
        assert_eq!(ack_json["type"], "cano_input_ack");
        assert_eq!(ack_json["operation_id"], "op-new");
        #[cfg(unix)]
        {
            assert_eq!(ack_json["outcome"], "written");
            assert_eq!(String::from_utf8(written.lock().unwrap().clone()).unwrap(), "{\"type\":\"user\",\"ok\":true}\n");
        }
        #[cfg(not(unix))]
        {
            assert_eq!(ack_json["outcome"], "not_written");
            assert!(inner.stdin.lock().await.is_none(), "no Windows, takeover interrompido invalida o pipe");
        }

        drop(c2_w);
        drop(c2_r);
        drop(c1_w);
        drop(c1_r);
        let _ = tokio::time::timeout(Duration::from_secs(5), t1).await;
        let _ = tokio::time::timeout(Duration::from_secs(5), t2).await;
    }

    #[tokio::test]
    async fn partial_write_interrupted_on_reconnect_preserves_ndjson_framing() {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let written = Arc::new(Mutex::new(Vec::new()));
        let pipe = PartialThenStalledStdin {
            first_chunk: 5,
            entered_stall: entered.clone(),
            release: release.clone(),
            notified: false,
            written: written.clone(),
        };
        let mut state = State::default();
        // Simula uma permissão pendente no Tracker para provar que `control_response` interrompida no meio
        // só limpa `pendentes` depois que a cauda terminar de drenar no pipe.
        state.tracker.observe_child(r#"{"type":"control_request","request_id":"perm-1","request":{"subtype":"can_use_tool","tool_name":"Bash"}}"#);
        let inner = Arc::new(Inner {
            state: Mutex::new(state),
            stdin: tokio::sync::Mutex::new(Some(StdinState::new(Box::new(pipe)))),
            delivered: Notify::new(),
            token: Some("tok".into()),
            pid: 42,
        });

        let (t1, c1_r, mut c1_w, _) = connect_client(&inner).await;
        let resp_frame = r#"{"type":"control_response","response":{"subtype":"success","request_id":"perm-1","response":{}}}"#;
        let cmd1 = serde_json::json!({"type":"cano_input","operation_id":"op-1","frame":resp_frame});
        c1_w.write_all(format!("{cmd1}\n").as_bytes()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), entered.notified()).await.unwrap();

        // Cliente 2 assume durante escrita parcial travada: a permissão ainda NÃO foi respondida por inteiro.
        let (t2, mut c2_r, mut c2_w, snap2_bytes) = connect_client(&inner).await;
        let snap2_json: serde_json::Value = serde_json::from_slice(&snap2_bytes).unwrap();
        assert_eq!(snap2_json["pendentes"].as_array().map(Vec::len), Some(1),
            "permissão não pode ser marcada como respondida antes da cauda drenar");

        // Quando o pipe volta a drenar:
        // - Unix: o próximo frame termina a linha anterior (observada no Tracker) antes de escrever o novo JSON.
        // - Windows: o pipe foi invalidado no takeover, então a nova escrita recebe `not_written`.
        release.store(true, Ordering::Release);
        let cmd2 = serde_json::json!({"type":"cano_input","operation_id":"op-2","frame":"{\"type\":\"user\",\"n\":2}"});
        c2_w.write_all(format!("{cmd2}\n").as_bytes()).await.unwrap();
        let ack = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut c2_r, protocol::MAX_FRAME)).await.unwrap().unwrap();
        let Some(Frame::Line(ack_bytes)) = ack else { panic!("esperava cano_input_ack") };
        let ack_json: serde_json::Value = serde_json::from_slice(&ack_bytes).unwrap();
        assert_eq!(ack_json["operation_id"], "op-2");
        #[cfg(unix)]
        {
            assert_eq!(ack_json["outcome"], "written");
            let out = String::from_utf8(written.lock().unwrap().clone()).unwrap();
            let lines: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).expect("cada linha precisa ser JSON válido")).collect();
            assert_eq!(lines, vec![
                serde_json::from_str::<serde_json::Value>(resp_frame).unwrap(),
                serde_json::json!({"type":"user","n":2}),
            ]);
            let after_snap: serde_json::Value = serde_json::from_str(
                &inner.state().tracker.snapshot(42, &VecDeque::new(), None)
            ).unwrap();
            assert_eq!(after_snap["pendentes"].as_array().map(Vec::len), Some(0),
                "depois que a cauda de control_response drena, o Tracker deve limpar a permissão");
        }
        #[cfg(not(unix))]
        {
            assert_eq!(ack_json["outcome"], "not_written");
            assert!(inner.stdin.lock().await.is_none(), "no Windows, escrita parcial interrompida invalida o pipe");
        }

        drop(c2_w);
        drop(c2_r);
        drop(c1_w);
        drop(c1_r);
        let _ = tokio::time::timeout(Duration::from_secs(5), t1).await;
        let _ = tokio::time::timeout(Duration::from_secs(5), t2).await;
    }

    #[tokio::test]
    async fn tcp_accept_enables_nodelay() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connect = tokio::spawn(async move { tokio::net::TcpStream::connect(addr).await.unwrap() });
        let (accepted, _) = listener.accept().await.unwrap();
        configure_tcp_stream(&accepted);
        assert!(accepted.nodelay().unwrap(), "socket aceito pelo cano deve ligar TCP_NODELAY");
        let _client = connect.await.unwrap();
    }
}
