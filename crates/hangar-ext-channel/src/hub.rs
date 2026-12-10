//! Hub de assinantes, handshake `register` -> `registered`, difusão de eventos e limpeza no EOF.
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, mpsc, watch};

use crate::discovery::{remove_discovery, write_discovery};
use crate::error::ChannelError;
use crate::floats::{FloatBoard, validate_absence};
use crate::framing::{MAX_FRAME_BYTES, read_frame, write_frame};
use crate::protocol::{
    AbsenceNotice, ClientMessage, DiscoveryInfo, ExternalPane, GroupSummary, PROTOCOL_VERSION, SERVER_CAPABILITIES,
    ServerMessage, SessionSummary, ToastKind, UiPolicy,
};
use crate::transport::{ChannelStream, ListenAddress, Listener};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const INITIAL_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
const SNAPSHOT_RESYNC_RETRIES: usize = 3;
const EVENT_HISTORY_LIMIT: usize = 256;
const CLIENT_QUEUE_CAPACITY: usize = 128;
const MAX_ID_CHARS: usize = 64;

/// Mantém viva a origem do snapshot do `prime_snapshot` até o registro terminar.
pub type PrimeGuard = Box<dyn std::any::Any + Send>;

/// Ponte entre o canal IPC e o estado do servidor (`Mods`, sessões e grupos).
pub trait ExtSink: Send + Sync + 'static {
    /// Aquece a origem do snapshot quando ociosa antes de `snapshot()` ser chamado no handshake.
    /// O guarda devolvido segura a origem acordada até o registro ler o snapshot.
    fn prime_snapshot(&self) -> Pin<Box<dyn Future<Output = Option<PrimeGuard>> + Send + '_>> {
        Box::pin(async { None })
    }

    /// Snapshot atual de sessões e grupos vivos (sem texto de conversa).
    /// `None` indica que a lista está temporariamente indisponível (não deve ser tratada como vazia).
    fn snapshot(&self) -> Option<(Vec<SessionSummary>, Vec<GroupSummary>)>;

    /// Publica faixa, cartão de contexto e painéis de um plugin externo para `session`.
    #[allow(clippy::too_many_arguments)]
    fn publish_ui(
        &self,
        plugin_id: &str,
        policy: UiPolicy,
        session: &str,
        above: Option<Value>,
        context_card: Option<Value>,
        panes: Vec<ExternalPane>,
        shown_id: Option<String>,
        caps: Vec<String>,
    );

    /// Remove a UI de `plugin_id` para uma sessão específica.
    fn clear_ui(&self, plugin_id: &str, session: &str);

    /// Remove toda a UI publicada por `plugin_id` em todas as sessões (chamado no EOF/queda).
    fn clear_plugin(&self, plugin_id: &str);

    /// Publica um aviso (`toast`) de `plugin_id` para `session`, respeitando a classificação `kind`.
    fn toast(&self, plugin_id: &str, session: &str, text: &str, timeout_ms: u64, kind: ToastKind);
}

#[derive(Clone)]
struct Subscriber {
    plugin_id: String,
    subscribe: HashSet<String>,
    tx: mpsc::Sender<ServerMessage>,
    cancel: Arc<Notify>,
}

/// Evento guardado para quem volta: `target` restringe a entrega a um `plugin_id` (respostas às janelas dele).
struct Recorded {
    seq: u64,
    event: String,
    payload: Value,
    target: Option<String>,
}

#[derive(Default)]
struct HubInner {
    seq: u64,
    subscribers: HashMap<u64, Subscriber>,
    history: VecDeque<Recorded>,
}

impl HubInner {
    fn record(&mut self, event: &str, payload: Value, target: Option<&str>) -> ServerMessage {
        self.seq += 1;
        let seq = self.seq;
        self.history.push_back(Recorded { seq, event: event.to_owned(), payload: payload.clone(), target: target.map(str::to_owned) });
        while self.history.len() > EVENT_HISTORY_LIMIT {
            self.history.pop_front();
        }
        ServerMessage::Event { seq, event: event.to_owned(), payload }
    }

    /// Grava e entrega o evento: com `target`, só às conexões desse plugin (fora do filtro `subscribe`); sem ele, a quem
    /// assina o evento. `try_send` sob a mesma trava garante entrega ao vivo na ordem estrita de `seq`. Devolve se
    /// alguma conexão o recebeu.
    fn emit(&mut self, event: &str, payload: Value, target: Option<&str>) -> bool {
        let frame = self.record(event, payload, target);
        let wants = |sub: &&Subscriber| match target {
            Some(plugin_id) => sub.plugin_id == plugin_id,
            None => sub.subscribe.is_empty() || sub.subscribe.contains(event),
        };
        let mut delivered = false;
        for sub in self.subscribers.values().filter(wants) {
            if sub.tx.try_send(frame.clone()).is_ok() {
                delivered = true;
            } else {
                sub.cancel.notify_one();
            }
        }
        // O evento dirigido que ninguém recebeu foi recusado a quem pediu: a reconexão não o repete depois.
        if target.is_some() && !delivered {
            self.history.pop_back();
        }
        delivered
    }
}

/// Evento só para as conexões de `plugin_id`; `false` quando nenhuma o recebeu (sem conexão ou fila cheia).
fn send_targeted(inner: &Mutex<HubInner>, plugin_id: &str, event: &str, payload: Value) -> bool {
    let mut inner = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !inner.subscribers.values().any(|sub| sub.plugin_id == plugin_id) {
        return false;
    }
    inner.emit(event, payload, Some(plugin_id))
}

/// Estado compartilhado do canal IPC para emitir eventos em tempo real e consultar assinantes ativos.
#[derive(Clone)]
pub struct ChannelHub {
    token: Arc<str>,
    sink: Arc<dyn ExtSink>,
    floats: FloatBoard,
    inner: Arc<Mutex<HubInner>>,
    next_conn_id: Arc<AtomicU64>,
    active_count: watch::Sender<usize>,
    shutdown: watch::Sender<bool>,
}

impl ChannelHub {
    /// Cria um novo hub de canal IPC autenticado por `token`, ligado ao `sink` e ao quadro `floats`.
    pub fn new(token: impl Into<String>, sink: Arc<dyn ExtSink>, floats: FloatBoard) -> Self {
        let (active_count, _) = watch::channel(0usize);
        let (shutdown, _) = watch::channel(false);
        // `seq` parte do relógio: o `last_seq` de um processo anterior fica abaixo do histórico deste e força resync.
        let inner = Arc::new(Mutex::new(HubInner { seq: epoch_seq(), ..HubInner::default() }));
        let target = inner.clone();
        floats.attach(Arc::new(move |plugin, event, payload| send_targeted(&target, plugin, event, payload)));
        Self {
            token: Arc::from(token.into()),
            sink,
            floats,
            inner,
            next_conn_id: Arc::new(AtomicU64::new(1)),
            active_count,
            shutdown,
        }
    }

    /// Sinaliza encerramento para todas as conexões ativas (e futuras) do hub.
    pub fn close_all(&self) {
        self.shutdown.send_replace(true);
    }

    /// Canal `watch` com a quantidade atual de assinantes registrados (0 quando ocioso).
    pub fn subscriber_count(&self) -> watch::Receiver<usize> {
        self.active_count.subscribe()
    }

    /// Quadro das janelas flutuantes que os clientes deste hub publicam.
    pub fn floats(&self) -> &FloatBoard {
        &self.floats
    }

    /// Publica um evento em tempo real para todos os assinantes inscritos nele (ex.: `session.updated`).
    pub fn broadcast_event(&self, event: &str, payload: Value) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.emit(event, payload, None);
        inner.seq
    }

    /// Atende uma única conexão bidirecional do início (handshake `register`) até o EOF.
    pub async fn serve_stream<S: ChannelStream>(&self, stream: S) {
        let mut shutdown_rx = self.shutdown.subscribe();
        if *shutdown_rx.borrow() {
            return;
        }
        let (mut reader, mut writer) = tokio::io::split(stream);
        let Some(registration) = self.perform_handshake(&mut reader, &mut writer, &mut shutdown_rx).await else {
            return;
        };

        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel::<ServerMessage>(CLIENT_QUEUE_CAPACITY);
        let cancel = Arc::new(Notify::new());
        let prime_guard = tokio::select! {
            biased;
            _ = shutdown_rx.changed() => return,
            guard = self.sink.prime_snapshot() => guard,
        };
        if *shutdown_rx.borrow() {
            return;
        }
        let registered = self.register_subscriber(conn_id, &registration, tx.clone(), cancel.clone());
        drop(prime_guard);
        let (registered_msg, missed) = match registered {
            Ok(pair) => pair,
            Err((code, message)) => {
                let _ = tokio::time::timeout(
                    INITIAL_WRITE_TIMEOUT,
                    write_frame(&mut writer, &ServerMessage::Error { code: code.into(), message }),
                ).await;
                return;
            }
        };

        if !self.send_initial_frames(&mut writer, &registered_msg, &missed, &cancel, &mut shutdown_rx).await {
            self.unregister_subscriber(conn_id, &registration.plugin_id);
            return;
        }

        let mut writer_task = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if write_frame(&mut writer, &msg).await.is_err() {
                    break;
                }
            }
        });

        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = cancel.notified() => break,
                _ = &mut writer_task => break,
                frame = read_frame::<_, ClientMessage>(&mut reader) => match frame {
                    Ok(Some(msg)) => self.handle_client_message(&registration, &tx, msg),
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(code = "ext_channel_invalid_frame", plugin = %registration.plugin_id, %error, "quadro inválido do plugin externo; conexão encerrada");
                        break;
                    }
                },
            }
        }

        writer_task.abort();
        self.unregister_subscriber(conn_id, &registration.plugin_id);
    }

    async fn perform_handshake<R, W>(
        &self,
        reader: &mut R,
        writer: &mut W,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> Option<Registration>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        if *shutdown_rx.borrow() {
            return None;
        }
        let read_res = tokio::select! {
            biased;
            _ = shutdown_rx.changed() => return None,
            res = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_frame::<_, ClientMessage>(reader)) => res,
        };
        let reg = match read_res {
            Ok(Ok(Some(msg))) => msg,
            Ok(Ok(None)) => return None,
            Ok(Err(error)) => {
                let _ = write_frame(writer, &ServerMessage::Error {
                    code: "invalid_frame".into(),
                    message: error.to_string(),
                }).await;
                return None;
            }
            Err(_) => {
                let _ = write_frame(writer, &ServerMessage::Error {
                    code: "handshake_timeout".into(),
                    message: "tempo esgotado aguardando register".into(),
                }).await;
                return None;
            }
        };
        match self.validate_register(reg) {
            Ok(reg) => Some(reg),
            Err((code, message)) => {
                let _ = write_frame(writer, &ServerMessage::Error { code: code.into(), message }).await;
                None
            }
        }
    }

    async fn send_initial_frames<W: AsyncWrite + Unpin>(
        &self,
        writer: &mut W,
        registered_msg: &ServerMessage,
        missed: &[ServerMessage],
        cancel: &Notify,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> bool {
        if *shutdown_rx.borrow() {
            return false;
        }
        let send_all = async {
            if write_frame(writer, registered_msg).await.is_err() {
                return false;
            }
            for event in missed {
                if write_frame(writer, event).await.is_err() {
                    return false;
                }
            }
            true
        };
        let deadline = tokio::time::sleep(INITIAL_WRITE_TIMEOUT);
        tokio::pin!(deadline);
        tokio::select! {
            biased;
            _ = shutdown_rx.changed() => false,
            _ = cancel.notified() => false,
            _ = &mut deadline => false,
            ok = send_all => ok,
        }
    }

    fn handle_client_message(&self, registration: &Registration, tx: &mpsc::Sender<ServerMessage>, msg: ClientMessage) {
        match msg {
            ClientMessage::UiPublish { session, above, context_card, panes, shown_id, caps } => {
                if !session.trim().is_empty() {
                    self.sink.publish_ui(
                        &registration.plugin_id,
                        registration.ui_policy,
                        &session,
                        above,
                        context_card,
                        panes.unwrap_or_default(),
                        shown_id,
                        caps.unwrap_or_default(),
                    );
                }
            }
            ClientMessage::UiClear { session } => {
                if !session.trim().is_empty() {
                    self.sink.clear_ui(&registration.plugin_id, &session);
                }
            }
            ClientMessage::UiToast { session, text, timeout_ms, kind } => {
                if !session.trim().is_empty() && !text.trim().is_empty() {
                    self.sink.toast(&registration.plugin_id, &session, &text, timeout_ms.unwrap_or(0), kind);
                }
            }
            ClientMessage::UiFloat(spec) => {
                if let Err(error) = self.floats.publish(&registration.plugin_id, spec) {
                    let _ = tx.try_send(ServerMessage::from(&error));
                }
            }
            ClientMessage::UiFloatClear { id } => self.floats.clear(&registration.plugin_id, &id),
            ClientMessage::Absence { absence } => {
                if let Err(error) = self.floats.set_absence(&registration.plugin_id, absence) {
                    let _ = tx.try_send(ServerMessage::from(&error));
                }
            }
            ClientMessage::Ping { ts } => {
                let _ = tx.try_send(ServerMessage::Pong { ts });
            }
            ClientMessage::Register { .. } | ClientMessage::Unknown => {}
        }
    }

    fn validate_register(&self, msg: ClientMessage) -> Result<Registration, (&'static str, String)> {
        let ClientMessage::Register {
            protocol,
            token,
            client_id,
            plugin_id,
            subscribe,
            ui_policy,
            last_seq,
            absence,
            ..
        } = msg
        else {
            return Err(("invalid_handshake", "a primeira mensagem deve ser register".into()));
        };
        if protocol != PROTOCOL_VERSION {
            return Err(("unsupported_protocol", format!("versão de protocolo {protocol} não suportada")));
        }
        if !tokens_equal(self.token.as_bytes(), token.as_bytes()) {
            return Err(("unauthorized", "token recusado".into()));
        }
        let client_id = clean_id(&client_id).ok_or(("invalid_handshake", "client_id inválido".into()))?;
        let plugin_id = clean_id(&plugin_id).ok_or(("invalid_handshake", "plugin_id inválido".into()))?;
        if let Some(Err(error)) = absence.as_ref().map(validate_absence) {
            return Err(("invalid_absence", error.to_string()));
        }
        Ok(Registration {
            _client_id: client_id,
            plugin_id,
            subscribe: subscribe.into_iter().collect(),
            ui_policy,
            last_seq,
            absence,
        })
    }

    fn register_subscriber(
        &self,
        conn_id: u64,
        reg: &Registration,
        tx: mpsc::Sender<ServerMessage>,
        cancel: Arc<Notify>,
    ) -> Result<(ServerMessage, Vec<ServerMessage>), (&'static str, String)> {
        let collect_since = |history: &VecDeque<Recorded>, after: u64| -> Vec<ServerMessage> {
            history
                .iter()
                .filter(|r| {
                    r.seq > after
                        && match &r.target {
                            Some(target) => *target == reg.plugin_id,
                            None => reg.subscribe.is_empty() || reg.subscribe.contains(&r.event),
                        }
                })
                .map(|r| ServerMessage::Event { seq: r.seq, event: r.event.clone(), payload: r.payload.clone() })
                .collect()
        };
        let mut force_resync = false;
        for _ in 0..SNAPSHOT_RESYNC_RETRIES {
            let seq_before = self.inner.lock().unwrap_or_else(PoisonError::into_inner).seq;
            if reg.last_seq.is_some_and(|last| last > seq_before) {
                force_resync = true;
            }
            let Some((sessions, groups)) = self.sink.snapshot() else {
                return Err(("snapshot_unavailable", "lista de sessões temporariamente indisponível".into()));
            };
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let current_seq = inner.seq;
            let oldest = inner.history.front().map(|r| r.seq);
            let covers_seq_before = current_seq == seq_before || oldest.is_some_and(|first| seq_before + 1 >= first);
            let incremental = if force_resync {
                None
            } else {
                match reg.last_seq {
                    Some(last) if last <= seq_before && last == current_seq => Some((false, Vec::new())),
                    Some(last) if last <= seq_before && last < current_seq && oldest.is_some_and(|first| last + 1 >= first) => {
                        Some((false, collect_since(&inner.history, last)))
                    }
                    _ => None,
                }
            };
            let (resync, missed) = match incremental {
                Some(pair) => pair,
                None if covers_seq_before => (true, collect_since(&inner.history, seq_before)),
                // Mais de 256 eventos giraram o histórico durante o snapshot: refaz para não omitir sessões.
                None => {
                    force_resync = true;
                    continue;
                }
            };
            let registered = ServerMessage::Registered {
                protocol: PROTOCOL_VERSION,
                server_capabilities: SERVER_CAPABILITIES.iter().map(|s| (*s).to_owned()).collect(),
                seq: current_seq,
                resync,
                sessions,
                groups,
            };
            let encoded_len = serde_json::to_vec(&registered).map(|v| v.len()).unwrap_or(usize::MAX);
            if encoded_len > MAX_FRAME_BYTES {
                return Err((
                    "snapshot_too_large",
                    format!("snapshot inicial excede o limite de {MAX_FRAME_BYTES} bytes"),
                ));
            }
            inner.subscribers.insert(
                conn_id,
                Subscriber {
                    plugin_id: reg.plugin_id.clone(),
                    subscribe: reg.subscribe.clone(),
                    tx,
                    cancel,
                },
            );
            self.active_count.send_replace(inner.subscribers.len());
            self.floats.connected(&reg.plugin_id, reg.absence.clone());
            return Ok((registered, missed));
        }
        Err(("resync_busy", "rajada de eventos durante snapshot inicial; tente reconectar".into()))
    }

    fn unregister_subscriber(&self, conn_id: u64, plugin_id: &str) {
        // Mantém `inner` retido durante `clear_plugin` para que reconexão concorrente do mesmo `plugin_id`
        // não publique antes da limpeza (ordem de travas única: `ChannelHub::inner` -> `Mods`, nunca o inverso).
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.subscribers.remove(&conn_id);
        if inner.subscribers.is_empty() {
            // Sem assinante a ponte para de emitir: o histórico deixa de ser contínuo e quem voltar precisa de resync.
            inner.history.clear();
            inner.seq += 1;
        }
        self.active_count.send_replace(inner.subscribers.len());
        let still_active = inner.subscribers.values().any(|sub| sub.plugin_id == plugin_id);
        if !still_active {
            self.floats.disconnected(plugin_id);
            self.sink.clear_plugin(plugin_id);
        }
    }
}

struct Registration {
    _client_id: String,
    plugin_id: String,
    subscribe: HashSet<String>,
    ui_policy: UiPolicy,
    last_seq: Option<u64>,
    absence: Option<AbsenceNotice>,
}

/// Servidor IPC em execução com limpeza automática de `ext-channel.json` e do socket no encerramento.
pub struct ExtChannelHandle {
    hub: ChannelHub,
    address: ListenAddress,
    home: PathBuf,
    shutdown_tx: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl ExtChannelHandle {
    /// Sobe o listener IPC para a casa `home`, grava `~/.hangar/run/ext-channel.json` e começa a aceitar conexões.
    ///
    /// # Errors
    ///
    /// Devolve [`ChannelError::Io`] se não conseguir abrir o socket/pipe ou gravar o arquivo de descoberta.
    pub fn start(home: PathBuf, token: impl Into<String>, sink: Arc<dyn ExtSink>, floats: FloatBoard) -> Result<Self, ChannelError> {
        let listener = Listener::bind(&home)?;
        Self::start_with_listener(home, listener, token, sink, floats, true)
    }

    #[cfg(unix)]
    #[doc(hidden)]
    pub fn start_unix_at(
        home: PathBuf,
        socket_path: PathBuf,
        token: impl Into<String>,
        sink: Arc<dyn ExtSink>,
        floats: FloatBoard,
    ) -> Result<Self, ChannelError> {
        let listener = Listener::bind_at(socket_path)?;
        Self::start_with_listener(home, listener, token, sink, floats, true)
    }

    fn start_with_listener(
        home: PathBuf,
        mut listener: Listener,
        token: impl Into<String>,
        sink: Arc<dyn ExtSink>,
        floats: FloatBoard,
        publish_discovery: bool,
    ) -> Result<Self, ChannelError> {
        let address = listener.address().clone();
        if publish_discovery {
            let info = DiscoveryInfo {
                version: PROTOCOL_VERSION,
                transport: address.transport.clone(),
                address: address.address.clone(),
                pid: std::process::id(),
                started_at: hangar_core::clock::wall_now(),
            };
            write_discovery(&home, &info)?;
        }
        let hub = ChannelHub::new(token, sink, floats);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let accept_hub = hub.clone();
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    Some(_) = connections.join_next(), if !connections.is_empty() => {}
                    accepted = listener.accept() => {
                        match accepted {
                            Ok(stream) => {
                                let conn_hub = accept_hub.clone();
                                connections.spawn(async move { conn_hub.serve_stream(stream).await });
                            }
                            Err(error) => {
                                tracing::warn!(code = "ext_channel_accept_failed", %error, "conexão IPC externa recusada");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }
            // Aguarda encerramento e limpeza (`unregister_subscriber`) das conexões ativas antes de soltar o listener.
            let _ = tokio::time::timeout(SHUTDOWN_DRAIN_TIMEOUT, async {
                while connections.join_next().await.is_some() {}
            }).await;
            connections.abort_all();
        });
        Ok(Self { hub, address, home, shutdown_tx, task })
    }

    /// Hub compartilhado para publicar eventos e consultar assinantes ativos.
    pub fn hub(&self) -> &ChannelHub {
        &self.hub
    }

    /// Endereço escutado pelo canal.
    pub fn address(&self) -> &ListenAddress {
        &self.address
    }

    /// Encerra o listener IPC, fecha conexões ativas e remove `~/.hangar/run/ext-channel.json` (e o socket Unix ao soltar o listener).
    pub async fn shutdown(self) {
        self.hub.close_all();
        // Remove o arquivo de descoberta antes de soltar o `Listener` (e seu `flock`), evitando apagar o arquivo de outro servidor.
        remove_discovery(&self.home);
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

fn epoch_seq() -> u64 {
    (hangar_core::clock::wall_now() * 1000.0) as u64
}

fn tokens_equal(expected: &[u8], provided: &[u8]) -> bool {
    !expected.is_empty() && expected.len() == provided.len() && bool::from(expected.ct_eq(provided))
}

pub(crate) fn clean_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ID_CHARS {
        return None;
    }
    trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        .then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::floats::ABSENCE_GRACE;
    use serde_json::json;

    // O programa de reinício precisa ser absoluto na plataforma que roda o teste.
    const PPC: &str = if cfg!(windows) { r"C:\ppc\ppc.exe" } else { "/usr/bin/ppc" };

    #[test]
    fn targeted_event_nobody_took_is_refused_and_not_replayed() {
        let inner = Mutex::new(HubInner::default());
        let (tx, mut rx) = mpsc::channel(1);
        let sub = Subscriber { plugin_id: "ppc".into(), subscribe: HashSet::new(), tx, cancel: Arc::new(Notify::new()) };
        inner.lock().unwrap().subscribers.insert(1, sub);
        assert!(send_targeted(&inner, "ppc", "float.action", json!({"n": 1})));
        // Fila cheia: a ação não chegou e não fica para a reconexão.
        assert!(!send_targeted(&inner, "ppc", "float.action", json!({"n": 2})));
        let history: Vec<Value> = inner.lock().unwrap().history.iter().map(|r| r.payload.clone()).collect();
        assert_eq!(history, vec![json!({"n": 1})]);
        assert!(rx.try_recv().is_ok());
    }

    #[derive(Default)]
    struct FakeSink {
        sessions: Mutex<Vec<SessionSummary>>,
        published: Mutex<Vec<(String, String, Option<Value>)>>,
        cleared_plugins: Mutex<Vec<String>>,
        toasts: Mutex<Vec<(String, String, String)>>,
    }

    impl ExtSink for FakeSink {
        fn snapshot(&self) -> Option<(Vec<SessionSummary>, Vec<GroupSummary>)> {
            Some((self.sessions.lock().unwrap().clone(), Vec::new()))
        }

        fn publish_ui(
            &self,
            plugin_id: &str,
            _policy: UiPolicy,
            session: &str,
            _above: Option<Value>,
            context_card: Option<Value>,
            _panes: Vec<ExternalPane>,
            _shown_id: Option<String>,
            _caps: Vec<String>,
        ) {
            self.published.lock().unwrap().push((plugin_id.into(), session.into(), context_card));
        }

        fn clear_ui(&self, _plugin_id: &str, _session: &str) {}

        fn clear_plugin(&self, plugin_id: &str) {
            self.cleared_plugins.lock().unwrap().push(plugin_id.into());
        }

        fn toast(&self, plugin_id: &str, session: &str, text: &str, _timeout_ms: u64, _kind: ToastKind) {
            self.toasts.lock().unwrap().push((plugin_id.into(), session.into(), text.into()));
        }
    }

    #[tokio::test]
    async fn register_rejects_bad_token_and_accepts_valid_flow_with_eof_cleanup() {
        let sink = Arc::new(FakeSink::default());
        sink.sessions.lock().unwrap().push(SessionSummary {
            name: "s1".into(),
            lifecycle_id: Some("k:abc".into()),
            provider: "antigravity".into(),
            cwd: Some("/work".into()),
            branch: Some("main".into()),
            state: "idle".into(),
            headless: true,
            group: None,
            native_plugins: Vec::new(),
        });
        let hub = ChannelHub::new("secret-token", sink.clone(), FloatBoard::default());

        // Token errado é recusado.
        let (mut bad_cli, bad_srv) = tokio::io::duplex(4096);
        let h_bad = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.serve_stream(bad_srv).await })
        };
        write_frame(&mut bad_cli, &ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "wrong".into(),
            client_id: "c1".into(),
            plugin_id: "demo".into(),
            subscribe: vec!["session.updated".into()],
            capabilities: vec![],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq: None,
            absence: None,
        }).await.unwrap();
        let err_reply: ServerMessage = read_frame(&mut bad_cli).await.unwrap().unwrap();
        assert!(matches!(err_reply, ServerMessage::Error { code, .. } if code == "unauthorized"));
        let _ = h_bad.await;

        // Conexão válida recebe snapshot, publica UI, recebe evento filtrado e limpa ao fechar.
        let (mut cli, srv) = tokio::io::duplex(8192);
        let h_ok = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.serve_stream(srv).await })
        };
        write_frame(&mut cli, &ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "secret-token".into(),
            client_id: "c1".into(),
            plugin_id: "demo".into(),
            subscribe: vec!["session.updated".into()],
            capabilities: vec!["ui.context_card.v1".into()],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq: None,
            absence: None,
        }).await.unwrap();
        let reg: ServerMessage = read_frame(&mut cli).await.unwrap().unwrap();
        match reg {
            ServerMessage::Registered { sessions, resync, .. } => {
                assert!(resync);
                assert_eq!(sessions.len(), 1);
                assert_eq!(sessions[0].name, "s1");
            }
            other => panic!("esperava Registered, veio {other:?}"),
        }

        // Evento não assinado não chega; evento assinado chega com seq.
        hub.broadcast_event("group.changed", json!({"id": "g1"}));
        let seq = hub.broadcast_event("session.updated", json!({"name": "s1", "state": "working"}));
        let ev: ServerMessage = read_frame(&mut cli).await.unwrap().unwrap();
        assert_eq!(ev, ServerMessage::Event { seq, event: "session.updated".into(), payload: json!({"name": "s1", "state": "working"}) });

        write_frame(&mut cli, &ClientMessage::UiPublish {
            session: "s1".into(),
            above: None,
            context_card: Some(json!({"title": "Card"})),
            panes: None,
            shown_id: None,
            caps: None,
        }).await.unwrap();
        write_frame(&mut cli, &ClientMessage::UiToast {
            session: "s1".into(),
            text: "ok".into(),
            timeout_ms: Some(3000),
            kind: ToastKind::ActionError,
        }).await.unwrap();
        write_frame(&mut cli, &ClientMessage::Ping { ts: Some(7) }).await.unwrap();
        let pong: ServerMessage = read_frame(&mut cli).await.unwrap().unwrap();
        assert_eq!(pong, ServerMessage::Pong { ts: Some(7) });

        // Fecha o cliente: `clear_plugin` dispara automaticamente.
        drop(cli);
        h_ok.await.unwrap();
        assert_eq!(sink.published.lock().unwrap().len(), 1);
        assert_eq!(sink.toasts.lock().unwrap().len(), 1);
        assert_eq!(sink.cleared_plugins.lock().unwrap().as_slice(), ["demo"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_listener_writes_discovery_and_cleans_up_on_shutdown() {
        use std::path::Path;
        let home = tempfile::tempdir().unwrap();
        let sink = Arc::new(FakeSink::default());
        let handle = ExtChannelHandle::start(home.path().to_path_buf(), "tok", sink, FloatBoard::default()).unwrap();
        let discovery = crate::discovery::read_discovery(home.path()).unwrap().expect("discovery");
        assert_eq!(discovery.transport, "unix");
        let mut stream = crate::transport::connect_unix(Path::new(&discovery.address)).await.unwrap();
        write_frame(&mut stream, &ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "tok".into(),
            client_id: "u1".into(),
            plugin_id: "plug".into(),
            subscribe: vec![],
            capabilities: vec![],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq: None,
            absence: None,
        }).await.unwrap();
        let reply: ServerMessage = read_frame(&mut stream).await.unwrap().unwrap();
        assert!(matches!(reply, ServerMessage::Registered { .. }));
        drop(stream);
        handle.shutdown().await;
        assert_eq!(crate::discovery::read_discovery(home.path()).unwrap(), None);
        assert!(!Path::new(&discovery.address).exists());
    }

    #[tokio::test]
    async fn stale_last_seq_after_restart_forces_resync_and_retries_on_burst() {
        struct BurstSink {
            hub_slot: Mutex<Option<ChannelHub>>,
            calls: AtomicU64,
        }
        impl ExtSink for BurstSink {
            fn snapshot(&self) -> Option<(Vec<SessionSummary>, Vec<GroupSummary>)> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                if n == 0 && let Some(hub) = self.hub_slot.lock().unwrap().clone() {
                    // Simula rajada de 300 eventos durante o primeiro snapshot com `seq_before == 0`.
                    for i in 1..=300 {
                        hub.broadcast_event("session.updated", json!({"n": i}));
                    }
                }
                Some((Vec::new(), Vec::new()))
            }
            fn publish_ui(&self, _: &str, _: UiPolicy, _: &str, _: Option<Value>, _: Option<Value>, _: Vec<ExternalPane>, _: Option<String>, _: Vec<String>) {}
            fn clear_ui(&self, _: &str, _: &str) {}
            fn clear_plugin(&self, _: &str) {}
            fn toast(&self, _: &str, _: &str, _: &str, _: u64, _: ToastKind) {}
        }

        let sink = Arc::new(BurstSink { hub_slot: Mutex::new(None), calls: AtomicU64::new(0) });
        let hub = ChannelHub::new("tok", sink.clone(), FloatBoard::default());
        *sink.hub_slot.lock().unwrap() = Some(hub.clone());
        let base = hub.inner.lock().unwrap().seq;

        let (mut cli, srv) = tokio::io::duplex(8192);
        let task = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.serve_stream(srv).await })
        };
        // Cliente traz `last_seq = 300` de antes de um reinício: não pode ser aceito como `resync: false`.
        write_frame(&mut cli, &ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "tok".into(),
            client_id: "c1".into(),
            plugin_id: "demo".into(),
            subscribe: vec![],
            capabilities: vec![],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq: Some(300),
            absence: None,
        }).await.unwrap();
        let reply: ServerMessage = read_frame(&mut cli).await.unwrap().unwrap();
        match reply {
            ServerMessage::Registered { resync, seq, .. } => {
                assert!(resync, "last_seq de outro processo deve exigir resync");
                assert_eq!(seq, base + 300);
            }
            other => panic!("esperava Registered, veio {other:?}"),
        }
        assert_eq!(sink.calls.load(Ordering::SeqCst), 2, "deve refazer snapshot após estouro de histórico");
        drop(cli);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn reconnect_after_idle_gap_forces_resync() {
        let sink = Arc::new(FakeSink::default());
        let hub = ChannelHub::new("tok", sink, FloatBoard::default());
        let register = |last_seq| ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "tok".into(),
            client_id: "c1".into(),
            plugin_id: "demo".into(),
            subscribe: vec![],
            capabilities: vec![],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq,
            absence: None,
        };

        let (mut cli, srv) = tokio::io::duplex(8192);
        let task = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.serve_stream(srv).await })
        };
        write_frame(&mut cli, &register(None)).await.unwrap();
        let _: ServerMessage = read_frame(&mut cli).await.unwrap().unwrap();
        let seq = hub.broadcast_event("session.updated", json!({"name": "s1"}));
        let _: ServerMessage = read_frame(&mut cli).await.unwrap().unwrap();
        drop(cli);
        task.await.unwrap();

        // Sem assinante nada foi emitido: o cliente que volta com o último seq visto não pode receber `resync: false`.
        let (mut cli, srv) = tokio::io::duplex(8192);
        let task = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.serve_stream(srv).await })
        };
        write_frame(&mut cli, &register(Some(seq))).await.unwrap();
        match read_frame::<_, ServerMessage>(&mut cli).await.unwrap().unwrap() {
            ServerMessage::Registered { resync, .. } => assert!(resync, "volta depois de período ocioso exige resync"),
            other => panic!("esperava Registered, veio {other:?}"),
        }
        drop(cli);
        task.await.unwrap();
    }

    fn float_view(board: &FloatBoard) -> Value {
        serde_json::from_str(&board.subscribe().borrow()).unwrap()
    }

    fn health_alert(severity: crate::protocol::FloatSeverity) -> crate::protocol::FloatSpec {
        use crate::protocol::{ActionVariant, FloatAction, FloatKind, FloatSpec};
        FloatSpec {
            id: "health".into(),
            kind: FloatKind::Alert,
            severity,
            label: Some("PPC".into()),
            title: "O PPC precisa de atenção".into(),
            meta: None,
            body: Some("Credencial do GitLab".into()),
            items: Vec::new(),
            actions: vec![FloatAction { id: "fix".into(), label: "Corrigir".into(), variant: ActionVariant::Primary, session: None }],
            dismissible: true,
            dismiss_label: None,
            auto_close_ms: None,
            busy: false,
        }
    }

    async fn sync_ping<S: AsyncRead + AsyncWrite + Unpin>(cli: &mut S, ts: u64) {
        write_frame(cli, &ClientMessage::Ping { ts: Some(ts) }).await.unwrap();
        let pong: ServerMessage = read_frame(cli).await.unwrap().unwrap();
        assert_eq!(pong, ServerMessage::Pong { ts: Some(ts) });
    }

    #[tokio::test(start_paused = true)]
    async fn ui_float_routes_click_and_dismiss_to_the_publisher_and_absence_follows_the_connection() {
        use crate::protocol::FloatSeverity;
        let board = FloatBoard::default();
        let hub = ChannelHub::new("tok", Arc::new(FakeSink::default()), board.clone());
        let register = |plugin: &str, absence| ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "tok".into(),
            client_id: format!("{plugin}-1"),
            plugin_id: plugin.into(),
            subscribe: vec!["session.updated".into()],
            capabilities: vec!["ui.float.v1".into()],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq: None,
            absence,
        };
        let connect = |hub: &ChannelHub| {
            let (cli, srv) = tokio::io::duplex(16 * 1024);
            let hub = hub.clone();
            (cli, tokio::spawn(async move { hub.serve_stream(srv).await }))
        };
        let notice = AbsenceNotice {
            title: "PPC parado".into(),
            detail: None,
            label: Some("PPC".into()),
            restart: vec![PPC.into(), "daemon".into(), "start".into()],
            restart_label: None,
        };

        let (mut ppc, ppc_task) = connect(&hub);
        write_frame(&mut ppc, &register("ppc", Some(notice))).await.unwrap();
        assert!(matches!(read_frame::<_, ServerMessage>(&mut ppc).await.unwrap().unwrap(), ServerMessage::Registered { .. }));
        let (mut other, other_task) = connect(&hub);
        write_frame(&mut other, &register("other", None)).await.unwrap();
        assert!(matches!(read_frame::<_, ServerMessage>(&mut other).await.unwrap().unwrap(), ServerMessage::Registered { .. }));

        write_frame(&mut ppc, &ClientMessage::UiFloat(health_alert(FloatSeverity::Warn))).await.unwrap();
        sync_ping(&mut ppc, 1).await;
        let view = float_view(&board);
        assert_eq!(view["floats"][0]["plugin"], "ppc");
        assert_eq!(view["floats"][0]["id"], "health");
        assert_eq!(view["floats"][0]["dismissed"], false);

        // Conteúdo fora dos limites volta como erro, sem derrubar a conexão.
        let mut bad = health_alert(FloatSeverity::Warn);
        bad.id = "com espaço".into();
        write_frame(&mut ppc, &ClientMessage::UiFloat(bad)).await.unwrap();
        match read_frame::<_, ServerMessage>(&mut ppc).await.unwrap().unwrap() {
            ServerMessage::Error { code, .. } => assert_eq!(code, "invalid_float"),
            other => panic!("esperava Error, veio {other:?}"),
        }

        // O clique chega só a quem publicou.
        board.action("ppc", "health", "fix").unwrap();
        match read_frame::<_, ServerMessage>(&mut ppc).await.unwrap().unwrap() {
            ServerMessage::Event { event, payload, .. } => {
                assert_eq!(event, "float.action");
                assert_eq!(payload, json!({"id": "health", "action": "fix"}));
            }
            other => panic!("esperava float.action, veio {other:?}"),
        }
        assert_eq!(board.action("ppc", "health", "nope"), Err(crate::floats::FloatError::UnknownAction));

        board.dismiss("ppc", "health").unwrap();
        match read_frame::<_, ServerMessage>(&mut ppc).await.unwrap().unwrap() {
            ServerMessage::Event { event, payload, .. } => {
                assert_eq!(event, "float.dismissed");
                assert_eq!(payload, json!({"id": "health"}));
            }
            other => panic!("esperava float.dismissed, veio {other:?}"),
        }
        assert_eq!(float_view(&board)["floats"][0]["dismissed"], true);
        sync_ping(&mut other, 2).await;

        // O mesmo alerta publicado de novo continua recolhido; mais grave volta a flutuar.
        write_frame(&mut ppc, &ClientMessage::UiFloat(health_alert(FloatSeverity::Warn))).await.unwrap();
        sync_ping(&mut ppc, 3).await;
        assert_eq!(float_view(&board)["floats"][0]["dismissed"], true);
        write_frame(&mut ppc, &ClientMessage::UiFloat(health_alert(FloatSeverity::Err))).await.unwrap();
        sync_ping(&mut ppc, 4).await;
        assert_eq!(float_view(&board)["floats"][0]["dismissed"], false);

        // Sem o cliente, as janelas dele saem; o aviso de ausência só depois do prazo.
        drop(ppc);
        ppc_task.await.unwrap();
        let view = float_view(&board);
        assert_eq!(view["floats"], json!([]));
        assert_eq!(view["absent"], json!([]));
        tokio::time::sleep(ABSENCE_GRACE + Duration::from_secs(1)).await;
        let view = float_view(&board);
        assert_eq!(view["absent"][0]["plugin"], "ppc");
        assert_eq!(view["absent"][0]["title"], "PPC parado");
        assert_eq!(view["absent"][0]["restart"], true);
        assert_eq!(board.begin_restart("ppc").unwrap().0, [PPC, "daemon", "start"]);

        // Ele volta: o aviso sai.
        let (mut ppc, ppc_task) = connect(&hub);
        write_frame(&mut ppc, &register("ppc", None)).await.unwrap();
        assert!(matches!(read_frame::<_, ServerMessage>(&mut ppc).await.unwrap().unwrap(), ServerMessage::Registered { .. }));
        assert_eq!(float_view(&board)["absent"], json!([]));

        drop(ppc);
        drop(other);
        ppc_task.await.unwrap();
        other_task.await.unwrap();
    }

    #[tokio::test]
    async fn register_refuses_restart_without_an_absolute_program() {
        let hub = ChannelHub::new("tok", Arc::new(FakeSink::default()), FloatBoard::default());
        let (mut cli, srv) = tokio::io::duplex(8192);
        let task = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.serve_stream(srv).await })
        };
        write_frame(&mut cli, &ClientMessage::Register {
            protocol: PROTOCOL_VERSION,
            token: "tok".into(),
            client_id: "c1".into(),
            plugin_id: "ppc".into(),
            subscribe: vec![],
            capabilities: vec![],
            ui_policy: UiPolicy::FallbackWhenNoNative,
            last_seq: None,
            absence: Some(AbsenceNotice {
                title: "PPC parado".into(),
                detail: None,
                label: None,
                restart: vec!["ppc".into(), "start".into()],
                restart_label: None,
            }),
        }).await.unwrap();
        match read_frame::<_, ServerMessage>(&mut cli).await.unwrap().unwrap() {
            ServerMessage::Error { code, .. } => assert_eq!(code, "invalid_absence"),
            other => panic!("esperava Error, veio {other:?}"),
        }
        task.await.unwrap();
    }
}
