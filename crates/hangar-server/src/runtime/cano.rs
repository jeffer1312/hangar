use super::protocol::*;
use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

const REUSE_BUF_CAP: usize = 64 * 1024;

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
type Socket = Box<dyn Stream>;

pub enum IoEvent {
    Line(Value),
    WriteAck { operation_id: String, outcome: WriteOutcome },
    WriteGuardAck { operation_id: String, outcome: WriteOutcome, error: RuntimeError },
    Stderr(String),
    End { code: Option<i64> },
}

pub struct WireFrame {
    pub operation_id: String,
    pub frame: Value,
    /// Pedido `ui_*` da interface dos mods: sai a cada desenho e não muda a conversa, então o escritor
    /// não guarda o id para barrar repetição (a lista cresceria sem fim), não espera a confirmação e não
    /// avisa o ator de recusa: a superfície tem prazo próprio para cada pedido.
    pub ephemeral: bool,
    /// Pedido `ui_*` que age no mod: depois deste instante o escritor o descarta sem escrever, porque o app
    /// já ouviu que falhou. Quadro da conversa e desenho vão sem prazo.
    pub until: Option<Instant>,
    pub guard: Option<hangar_codex::client::RawWriteGuard>,
}

/// Folga do canal dos pedidos `ui_*`. Pequena de propósito: com o cano travado, os desenhos que não
/// cabem são descartados e a superfície os pede de novo no prazo, sem ocupar a fila da conversa.
pub const UI_CAPACITY: usize = 16;

pub struct CanoConnection {
    pub snapshot: CanoSnapshot,
    stream: BufReader<Socket>,
}

#[cfg(test)]
impl CanoConnection {
    pub(crate) fn from_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        snapshot: CanoSnapshot,
        stream: S,
    ) -> Self {
        Self { snapshot, stream: BufReader::new(Box::new(stream) as Socket) }
    }
}

pub struct IoTasks {
    pub writer: mpsc::Sender<WireFrame>,
    /// Canal próprio dos pedidos `ui_*`: o escritor sempre tira antes a conversa (`writer`).
    pub ui_writer: mpsc::Sender<WireFrame>,
    pub events: mpsc::Receiver<IoEvent>,
    // Visíveis no runtime: o transporte WebSocket monta as mesmas tarefas.
    pub(super) stop: watch::Sender<bool>,
    pub(super) preserve_threads: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(super) stop_outcome: Option<Arc<Mutex<Option<Result<(), RuntimeError>>>>>,
    pub(super) reader_task: JoinHandle<()>,
    pub(super) writer_task: JoinHandle<()>,
}

impl IoTasks {
    pub fn hold_lease(mut self, lease: std::sync::Arc<hangar_runtime_queue::Lease>) -> Self {
        let reader = self.reader_task;
        let writer = self.writer_task;
        let reader_lease = lease.clone();
        self.reader_task = tokio::spawn(async move { let _lease = reader_lease; let _ = reader.await; });
        self.writer_task = tokio::spawn(async move { let _lease = lease; let _ = writer.await; });
        self
    }

    /// Envia sem esperar, pelo canal do tipo do pedido. O que não cabe volta como erro: o ator recusa o
    /// da conversa e descarta o `ui_*`, que a superfície pede de novo no prazo.
    pub fn try_send(&self, frame: WireFrame) -> Result<(), WireFrame> {
        let writer = if frame.ephemeral { &self.ui_writer } else { &self.writer };
        writer.try_send(frame).map_err(|error| error.into_inner())
    }

    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = tokio::join!(self.reader_task, self.writer_task);
    }

    /// Encerra a conexão e devolve o desfecho do `thread/unsubscribe` quando há pool compartilhado.
    pub async fn stop_checked(self) -> Result<(), RuntimeError> {
        let outcome = self.stop_outcome.clone();
        self.stop().await;
        outcome
            .and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).take())
            .unwrap_or(Ok(()))
    }

    /// Desconecta do pool compartilhado sem enviar `thread/unsubscribe` (reinício do servidor ou rename).
    pub async fn stop_preserving_threads(self) {
        if let Some(flag) = &self.preserve_threads {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        self.stop().await;
    }
}

pub async fn read_bounded<R: AsyncBufRead + Unpin>(reader: &mut R, limit: usize) -> Result<Option<Value>, RuntimeError> {
    let mut frame = Vec::new();
    if !read_line_into(reader, &mut frame, limit).await? {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(&frame)
        .map_err(|_| RuntimeError::new("frame_json", "linha do cano inválida"))?;
    if !value.is_object() { return Err(RuntimeError::new("frame_shape", "linha do cano inválida")); }
    Ok(Some(value))
}

/// Lê até `\n` acumulando em `frame` sem limpar na entrada, mantendo cancel-safety no
/// `tokio::select!`. Quem chama limpa `frame` somente após consumir a linha completa.
/// Devolve `Ok(false)` em EOF limpo.
async fn read_line_into<R: AsyncBufRead + Unpin>(reader: &mut R, frame: &mut Vec<u8>, limit: usize) -> Result<bool, RuntimeError> {
    loop {
        let bytes = reader.fill_buf().await.map_err(|_| RuntimeError::new("cano_read", "conexão do cano encerrada"))?;
        if bytes.is_empty() {
            return if frame.is_empty() { Ok(false) } else { Err(RuntimeError::new("partial_frame", "linha incompleta no cano")) };
        }
        let end = bytes.iter().position(|b| *b == b'\n');
        let take = end.map_or(bytes.len(), |n| n + 1);
        if frame.len() + take > limit + 1 {
            return Err(RuntimeError::new("frame_limit", "linha do cano acima do teto"));
        }
        frame.extend_from_slice(&bytes[..take]);
        reader.consume(take);
        if end.is_some() {
            return Ok(true);
        }
    }
}

fn reset_reusable_buf(buf: &mut Vec<u8>) {
    buf.clear();
    if buf.capacity() > REUSE_BUF_CAP {
        buf.shrink_to(REUSE_BUF_CAP);
    }
}

async fn open(binding: &CanoBinding) -> Result<BufReader<Socket>, RuntimeError> {
    if binding.versao != 2 || binding.token.is_empty() || binding.token.contains(['\r', '\n']) {
        return Err(RuntimeError::new("cano_version", "cano sem suporte ao runtime nativo"));
    }
    let deadline = Instant::now() + LISTEN_WAIT;
    let connect = async {
        let socket: Socket = loop {
            let attempt: std::io::Result<Socket> = if let Some(address) = binding.escuta.strip_prefix("tcp:") {
                let address: std::net::SocketAddr = address.parse()
                    .map_err(|_| RuntimeError::new("cano_address", "endereço do cano inválido"))?;
                if !address.ip().is_loopback() { return Err(RuntimeError::new("cano_address", "cano fora do loopback")); }
                tokio::net::TcpStream::connect(address).await.map(|mut tcp| { hangar_core::net::nodelay(&mut tcp); Box::new(tcp) as Socket })
            } else if let Some(path) = binding.escuta.strip_prefix("unix:") {
                #[cfg(unix)]
                { tokio::net::UnixStream::connect(path).await.map(|unix| Box::new(unix) as Socket) }
                #[cfg(not(unix))]
                { let _ = path; return Err(RuntimeError::new("cano_address", "socket Unix indisponível")); }
            } else { return Err(RuntimeError::new("cano_address", "endereço do cano inválido")); };
            match attempt {
                Ok(socket) => break socket,
                // O cano recém-lançado ainda não escuta (escopo do systemd + exec levam milissegundos):
                // só "recusada" e "socket ausente" contam como subindo; outro erro responde na hora.
                Err(error) if matches!(error.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound)
                    && Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(50)).await,
                // O tipo do erro vai na mensagem: sem ele, uma falha rara não diz o que o sistema respondeu.
                Err(error) => return Err(RuntimeError { code: "cano_connect".into(),
                    message: format!("não foi possível conectar ao cano ({:?})", error.kind()) }),
            }
        };
        let mut reader = BufReader::new(socket);
        let header = format!("{}\n", binding.token);
        reader.get_mut().write_all(header.as_bytes()).await
            .map_err(|_| RuntimeError::new("cano_auth", "não foi possível autenticar no cano"))?;
        reader.get_mut().flush().await
            .map_err(|_| RuntimeError::new("cano_auth", "não foi possível autenticar no cano"))?;
        Ok(reader)
    };
    tokio::time::timeout(LISTEN_WAIT + Duration::from_secs(5), connect).await
        .map_err(|_| RuntimeError::new("cano_timeout", "cano não respondeu"))?
}

#[cfg(test)]
mod guard_tests {
    use super::*;
    use serde_json::json;
    use std::{pin::Pin,task::{Context,Poll},sync::atomic::{AtomicBool,Ordering}};

    struct DelayedWriter { current:Arc<AtomicBool>, bytes:Arc<Mutex<Vec<u8>>>, waited:bool, partial:bool }
    impl AsyncWrite for DelayedWriter {
        fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,bytes:&[u8]) -> Poll<std::io::Result<usize>> {
            if !self.waited {
                self.waited = true;
                self.current.store(false,Ordering::Release);
                if !self.partial { cx.waker().wake_by_ref(); return Poll::Pending; }
                self.bytes.lock().unwrap().push(bytes[0]);
                return Poll::Ready(Ok(1));
            }
            self.bytes.lock().unwrap().extend_from_slice(bytes);
            Poll::Ready(Ok(bytes.len()))
        }
        fn poll_flush(self:Pin<&mut Self>,_:&mut Context<'_>) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) }
        fn poll_shutdown(self:Pin<&mut Self>,_:&mut Context<'_>) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) }
    }
    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn interaction_is_checked_after_the_reader_releases_the_split_lock() {
        use std::sync::Condvar;
        use tokio::io::{AsyncReadExt,ReadBuf};
        struct ReaderHeld {
            entered:Option<std::sync::mpsc::Sender<()>>,
            release:Arc<(Mutex<bool>,Condvar)>,
            bytes:Arc<Mutex<Vec<u8>>>,
        }
        impl AsyncRead for ReaderHeld {
            fn poll_read(mut self:Pin<&mut Self>,_:&mut Context<'_>,buffer:&mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
                if let Some(entered) = self.entered.take() { entered.send(()).unwrap(); }
                let (released,condition) = &*self.release;
                let mut released = released.lock().unwrap();
                while !*released { released = condition.wait(released).unwrap(); }
                buffer.put_slice(b"x");
                Poll::Ready(Ok(()))
            }
        }
        impl AsyncWrite for ReaderHeld {
            fn poll_write(self:Pin<&mut Self>,_:&mut Context<'_>,bytes:&[u8]) -> Poll<std::io::Result<usize>> {
                self.bytes.lock().unwrap().extend_from_slice(bytes);
                Poll::Ready(Ok(bytes.len()))
            }
            fn poll_flush(self:Pin<&mut Self>,_:&mut Context<'_>) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) }
            fn poll_shutdown(self:Pin<&mut Self>,_:&mut Context<'_>) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) }
        }
        struct Attempt<W> { inner:W, entered:Option<std::sync::mpsc::Sender<()>> }
        impl<W:AsyncWrite+Unpin> AsyncWrite for Attempt<W> {
            fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,bytes:&[u8]) -> Poll<std::io::Result<usize>> {
                if let Some(entered) = self.entered.take() { entered.send(()).unwrap(); }
                Pin::new(&mut self.inner).poll_write(cx,bytes)
            }
            fn poll_flush(mut self:Pin<&mut Self>,cx:&mut Context<'_>) -> Poll<std::io::Result<()>> { Pin::new(&mut self.inner).poll_flush(cx) }
            fn poll_shutdown(mut self:Pin<&mut Self>,cx:&mut Context<'_>) -> Poll<std::io::Result<()>> { Pin::new(&mut self.inner).poll_shutdown(cx) }
        }
        struct Release(Arc<(Mutex<bool>,Condvar)>);
        impl Drop for Release {
            fn drop(&mut self) { let (released,condition) = &*self.0; *released.lock().unwrap() = true; condition.notify_all(); }
        }
        let release = Arc::new((Mutex::new(false),Condvar::new()));
        let release_on_drop = Release(release.clone());
        let bytes = Arc::new(Mutex::new(vec![]));
        let current = Arc::new(AtomicBool::new(true));
        let source = current.clone();
        let guard:hangar_codex::client::RawWriteGuard = Arc::new(move |_| {
            if source.load(Ordering::Acquire) { Ok(()) } else { Err("erro_interacao_desatualizada".into()) }
        });
        let (reader_entered,reader_waiting) = std::sync::mpsc::channel();
        let (writer_entered,writer_waiting) = std::sync::mpsc::channel();
        let (mut read,write,state) = guarded_split(ReaderHeld { entered:Some(reader_entered),release,bytes:bytes.clone() });
        state.lock().unwrap().prepare(Some(guard));
        let reader = tokio::spawn(async move { read.read_exact(&mut [0u8;1]).await.unwrap(); });
        reader_waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        let runtime = tokio::runtime::Handle::current();
        let writer = std::thread::spawn(move || runtime.block_on(async {
            let mut write = Attempt { inner:write,entered:Some(writer_entered) };
            guarded_bytes(&mut write,b"answer A",&state).await
        }));
        writer_waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        current.store(false,Ordering::Release);
        drop(release_on_drop);
        let (outcome,error) = writer.join().unwrap().unwrap_err();
        reader.await.unwrap();
        assert_eq!(outcome,WriteOutcome::NotWritten);
        assert_eq!(error.unwrap().code,"erro_interacao_desatualizada");
        assert!(bytes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn interaction_replacement_during_writer_wait_keeps_zero_bytes_and_its_code() {
        for partial in [false,true] {
            let current = Arc::new(AtomicBool::new(true));
            let source = current.clone();
            let guard:hangar_codex::client::RawWriteGuard = Arc::new(move |_| {
                if source.load(Ordering::Acquire) { Ok(()) } else { Err("erro_interacao_desatualizada".into()) }
            });
            let bytes = Arc::new(Mutex::new(vec![]));
            let (mut writer,state) = hangar_codex::client::GuardedSocket::new(DelayedWriter { current,bytes:bytes.clone(),waited:false,partial });
            state.lock().unwrap().prepare(Some(guard));
            let (outcome,error) = guarded_bytes(&mut writer,b"answer A",&state).await.unwrap_err();
            assert_eq!(outcome,if partial { WriteOutcome::Unknown } else { WriteOutcome::NotWritten });
            assert_eq!(error.unwrap().code,"erro_interacao_desatualizada");
            assert_eq!(bytes.lock().unwrap().len(),usize::from(partial));
        }
    }

    #[derive(Clone)] struct Capture(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self,data:&[u8]) -> std::io::Result<usize> { self.0.lock().unwrap().extend_from_slice(data); Ok(data.len()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }

    #[tokio::test]
    async fn a_broken_cano_line_leaves_its_cause_in_the_log() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let capture = Capture(output.clone());
        let subscriber = tracing_subscriber::fmt().without_time().with_ansi(false).with_writer(move||capture.clone()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let (ours,mut theirs) = tokio::io::duplex(4096);
        let snapshot = CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:1,init:None,aberto:true,pendentes:vec![],
            ultimo_result:None,rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) };
        let tasks = CanoConnection { snapshot,stream:BufReader::new(Box::new(ours)) }.start(1,4);
        theirs.write_all(b"not json\n").await.unwrap();
        tokio::time::timeout(Duration::from_secs(1),tasks.reader_task).await.unwrap().unwrap();
        let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(text.contains("code=frame_json"),"{text}");
    }

    /// Linha acima do teto não deixa a sessão parada em `working`: o canal de eventos fecha e o ator
    /// registra a queda (`cano_closed`).
    #[tokio::test]
    async fn a_cano_line_above_the_ceiling_closes_the_events_channel() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let capture = Capture(output.clone());
        let subscriber = tracing_subscriber::fmt().without_time().with_ansi(false).with_writer(move||capture.clone()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let (ours,mut theirs) = tokio::io::duplex(64 * 1024);
        let snapshot = CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:1,init:None,aberto:true,pendentes:vec![],
            ultimo_result:None,rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) };
        let mut tasks = CanoConnection { snapshot,stream:BufReader::new(Box::new(ours)) }.start(1,4);
        tokio::spawn(async move { let _ = theirs.write_all(&vec![b'x'; MAX_ENVELOPE + 2]).await; theirs });
        assert!(tokio::time::timeout(Duration::from_secs(10),tasks.events.recv()).await.unwrap().is_none());
        let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(text.contains("code=frame_limit"),"{text}");
    }

    /// Um surrogate UTF-16 solto na saída da CLI (`\ud83d` cortado) não pode derrubar `result`,
    /// `control_request` nem eco `user`: o escape solto vira U+FFFD e o frame chega ao motor.
    #[tokio::test]
    async fn cano_output_with_lone_surrogate_is_scrubbed_and_delivered() {
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let snapshot = CanoSnapshot { kind: "cano_snapshot".into(), versao: 2, pid: 1, init: None, aberto: true, pendentes: vec![],
            ultimo_result: None, rate_limit: None, stderr_tail: vec![], saiu: None, inflight: json!({}) };
        let mut tasks = CanoConnection { snapshot, stream: BufReader::new(Box::new(ours)) }.start(1, 8);
        let result_raw = r#"{"type":"result","result":"\ud83d \udc00 \ud83d\ude00 \\ud83d"}"#;
        let control_raw = r#"{"type":"control_request","request_id":"r1","request":{"tool":"Bash","input":"\ud83d"}}"#;
        let broken_raw = r#"{"type":"result", quebrado"#;
        let user_raw = r#"{"type":"user","message":{"content":"eco \ud83d"}}"#;
        for raw in [result_raw, control_raw, broken_raw, user_raw] {
            let envelope = json!({"type": "cano_output", "frame": raw});
            theirs.write_all(format!("{envelope}\n").as_bytes()).await.unwrap();
        }
        theirs.shutdown().await.unwrap();

        let first = tokio::time::timeout(Duration::from_secs(5), tasks.events.recv()).await.unwrap().unwrap();
        match first {
            IoEvent::Line(frame) => {
                assert_eq!(frame["type"], "result");
                assert_eq!(frame["result"], "\u{FFFD} \u{FFFD} \u{1F600} \\ud83d");
            }
            _ => panic!("esperava IoEvent::Line para result com surrogate solto"),
        }
        let second = tokio::time::timeout(Duration::from_secs(5), tasks.events.recv()).await.unwrap().unwrap();
        match second {
            IoEvent::Line(frame) => {
                assert_eq!(frame["type"], "control_request");
                assert_eq!(frame["request"]["input"], "\u{FFFD}");
            }
            _ => panic!("esperava IoEvent::Line para control_request com surrogate solto"),
        }
        let third = tokio::time::timeout(Duration::from_secs(5), tasks.events.recv()).await.unwrap().unwrap();
        match third {
            IoEvent::Line(frame) => {
                assert_eq!(frame["type"], "user");
                assert_eq!(frame["message"]["content"], "eco \u{FFFD}");
            }
            _ => panic!("esperava IoEvent::Line para eco user depois de frame quebrado"),
        }
        tasks.stop().await;
    }

    /// Reconexão/reattach ao cano com surrogate UTF-16 solto em `ultimo_result` ou `pendentes`
    /// limpa o escape antes de `CanoSnapshot::parse` e de `hydrate`, evitando erro `snapshot_line`.
    #[tokio::test]
    async fn cano_snapshot_with_lone_surrogate_is_scrubbed_and_parsed() {
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let raw_snapshot = json!({
            "type": "cano_snapshot",
            "versao": 2,
            "pid": 1,
            "init": r#"{"type":"system","subtype":"init","cwd":"ok \ud83d"}"#,
            "aberto": true,
            "pendentes": [r#"{"type":"control_request","request_id":"r1","request":{"input":"\ud83d"}}"#],
            "ultimo_result": r#"{"type":"result","result":"fim \udc00 \ud83d\ude00"}"#,
            "rate_limit": r#"{"type":"rate_limit_event","note":"\ud83d"}"#,
            "stderr_tail": [],
            "saiu": null,
            "inflight": {},
        });
        theirs.write_all(format!("{raw_snapshot}\n").as_bytes()).await.unwrap();
        let mut reader = BufReader::new(Box::new(ours) as Socket);
        let parsed = snapshot(&mut reader).await.expect("snapshot com surrogate solto deve ser aceito");
        let last: Value = serde_json::from_str(parsed.ultimo_result.as_deref().unwrap()).unwrap();
        assert_eq!(last["result"], "fim \u{FFFD} \u{1F600}");
        let pending: Value = serde_json::from_str(&parsed.pendentes[0]).unwrap();
        assert_eq!(pending["request"]["input"], "\u{FFFD}");
        let init: Value = serde_json::from_str(parsed.init.as_deref().unwrap()).unwrap();
        assert_eq!(init["cwd"], "ok \u{FFFD}");
    }

    /// `cano_output` aceita também `frame` já como objeto JSON (passo único sem escape/unescape),
    /// preservando a limpeza de surrogates UTF-16 soltos e a rejeição de envelopes fora do formato.
    #[tokio::test]
    async fn cano_output_accepts_object_frame_in_single_pass_including_surrogate() {
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let snapshot = CanoSnapshot { kind: "cano_snapshot".into(), versao: 2, pid: 1, init: None, aberto: true, pendentes: vec![],
            ultimo_result: None, rate_limit: None, stderr_tail: vec![], saiu: None, inflight: json!({}) };
        let mut tasks = CanoConnection { snapshot, stream: BufReader::new(Box::new(ours)) }.start(1, 8);
        theirs.write_all(b"{\"type\":\"cano_output\",\"frame\":{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"oi\"}}}}\n").await.unwrap();
        theirs.write_all(b"{\"type\":\"cano_output\",\"frame\":{\"type\":\"result\",\"result\":\"fim \\ud83d\"}}\n").await.unwrap();
        theirs.shutdown().await.unwrap();

        let first = tokio::time::timeout(Duration::from_secs(5), tasks.events.recv()).await.unwrap().unwrap();
        match first {
            IoEvent::Line(frame) => {
                assert_eq!(frame["type"], "stream_event");
                assert_eq!(frame["event"]["delta"]["text"], "oi");
            }
            _ => panic!("esperava IoEvent::Line para frame objeto"),
        }
        let second = tokio::time::timeout(Duration::from_secs(5), tasks.events.recv()).await.unwrap().unwrap();
        match second {
            IoEvent::Line(frame) => {
                assert_eq!(frame["type"], "result");
                assert_eq!(frame["result"], "fim \u{FFFD}");
            }
            _ => panic!("esperava IoEvent::Line para frame objeto com surrogate solto"),
        }
        tasks.stop().await;
    }

    #[test]
    fn write_input_envelope_matches_v2_contract() {
        let mut buf = Vec::new();
        let frame = r#"{"type":"user","message":{"content":"olá \"mundo\""}}"#;
        write_input_envelope(&mut buf, "op-1", frame);
        assert!(buf.ends_with(b"\n"));
        let parsed: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(parsed, json!({"type": "cano_input", "operation_id": "op-1", "frame": frame}));
    }

    /// Cancelamento no meio de uma linha (ex.: deadline vencendo no `tokio::select!`) preserva o
    /// prefixo já consumido em `frame` até o restante do quadro chegar.
    #[tokio::test]
    async fn read_line_into_is_cancel_safe_across_select_interruptions() {
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let mut reader = BufReader::new(ours);
        let mut frame = Vec::new();
        let full = "{\"type\":\"cano_output\",\"frame\":\"{\\\"type\\\":\\\"result\\\"}\"}\n";
        let (head, tail) = full.split_at(20);
        theirs.write_all(head.as_bytes()).await.unwrap();
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        cancel_tx.send(()).unwrap();
        let first = tokio::select! {
            biased;
            r = read_line_into(&mut reader, &mut frame, MAX_ENVELOPE) => Some(r),
            _ = &mut cancel_rx => None,
        };
        assert!(first.is_none(), "select cancelado antes do \\n não pode descartar prefixo");
        assert_eq!(frame.as_slice(), head.as_bytes(), "prefixo parcial precisa ficar preservado em frame após cancelamento");
        theirs.write_all(tail.as_bytes()).await.unwrap();
        let done = read_line_into(&mut reader, &mut frame, MAX_ENVELOPE).await.unwrap();
        assert!(done);
        let parsed = parse_envelope(&frame).unwrap();
        reset_reusable_buf(&mut frame);
        assert!(frame.is_empty());
        assert!(matches!(parsed, ParsedEnvelope::Output(v) if v["type"] == "result"));
    }

    #[test]
    fn parse_envelope_rejects_positional_arrays_before_and_after_scrub() {
        let err = parse_envelope(br#"["cano_saiu",null,null,null,null,0]"#).err().expect("array não é envelope");
        assert_eq!(err.code, "frame_shape");
        let err_scrub = parse_envelope(br#"["cano_saiu","\ud83d",null,null,null,0]"#).err().expect("array com surrogate também não é envelope");
        assert_eq!(err_scrub.code, "frame_shape");
    }
}

/// Quanto o `open` espera o cano lançado começar a escutar, como o Python antigo antes de matá-lo.
const LISTEN_WAIT: Duration = Duration::from_secs(10);

async fn snapshot(reader: &mut BufReader<Socket>) -> Result<CanoSnapshot, RuntimeError> {
    let mut value = tokio::time::timeout(Duration::from_secs(10), read_bounded(reader, MAX_FRAME)).await
        .map_err(|_| RuntimeError::new("cano_timeout", "snapshot não respondeu"))??
        .ok_or_else(|| RuntimeError::new("cano_eof", "cano encerrou antes do snapshot"))?;
    scrub_snapshot_lines(&mut value);
    CanoSnapshot::parse(value)
}

// Sem comparar pid: o sidecar guarda o do cano e o snapshot traz o do agente filho. Quem prova que é
// o cano certo é o token único por subida, já conferido em `open`.
pub async fn connect(binding: &CanoBinding) -> Result<CanoConnection, RuntimeError> {
    let mut stream = open(binding).await?;
    let snapshot = snapshot(&mut stream).await?;
    Ok(CanoConnection { snapshot, stream })
}

/// O stream abaixo do split guarda a escrita; este nível só conserva o recibo e a causa.
async fn guarded_bytes<W: AsyncWrite + Unpin>(write: &mut W, bytes: &[u8], state: &Mutex<hangar_codex::client::RawWriteState>)
    -> Result<(), (WriteOutcome, Option<RuntimeError>)> {
    use hangar_codex::client::{ClientError,raw_write_result};
    let result = async { write.write_all(bytes).await?; write.flush().await }.await
        .map_err(|error:std::io::Error|ClientError::Io(error.to_string()));
    raw_write_result(result,state).map_err(|error| match error {
        ClientError::NotWritten { code } => {
            let error = hangar_interactions::InteractionError::from_code(&code).map(hangar_claude_engine::protocol::runtime_error)
                .unwrap_or_else(||RuntimeError::new(&code,"escrita recusada pela guarda"));
            (WriteOutcome::NotWritten,Some(error))
        },
        ClientError::WriteUnknown { code } => (WriteOutcome::Unknown,Some(RuntimeError::new(&code,"escrita sem confirmação após mudança da interação"))),
        _ => (WriteOutcome::Unknown,None),
    })
}

fn guarded_split<S: AsyncRead + AsyncWrite + Unpin>(stream:S) -> (
    tokio::io::ReadHalf<hangar_codex::client::GuardedSocket<S>>,
    tokio::io::WriteHalf<hangar_codex::client::GuardedSocket<S>>,
    Arc<Mutex<hangar_codex::client::RawWriteState>>,
) {
    let (stream,state) = hangar_codex::client::GuardedSocket::new(stream);
    let (read,write) = tokio::io::split(stream);
    (read,write,state)
}

impl CanoConnection {
    pub fn start(self, _generation: u64, capacity: usize) -> IoTasks {
        let (read,mut write,write_state) = guarded_split(self.stream);
        let (writer, mut commands) = mpsc::channel::<WireFrame>(capacity.max(1));
        let (ui_writer, mut ui_commands) = mpsc::channel::<WireFrame>(UI_CAPACITY);
        let (events_tx, events) = mpsc::channel(capacity.max(1));
        let (stop, stop_rx) = watch::channel(false);
        let pending = Arc::new(Mutex::new(HashMap::<String, Instant>::new()));
        // Conexão perdida (EOF ou erro de leitura sem `cano_saiu`): o escritor sai junto e o canal de eventos
        // fecha; o ator vê a queda do transporte (`cano_closed`), não a saída do processo.
        let lost = Arc::new(tokio::sync::Notify::new());
        let reader_task = {
            let pending = pending.clone();
            let events = events_tx.clone();
            let lost = lost.clone();
            let mut stop = stop_rx.clone();
            let mut stopping = stop_rx.clone();
            tokio::spawn(async move {
                let work = async {
                    let mut read = BufReader::new(read);
                    let mut frame = Vec::new();
                    let mut timed_out = HashSet::new();
                    loop {
                        let deadline = pending.lock().unwrap().values().copied().min()
                            .unwrap_or_else(|| Instant::now() + Duration::from_secs(30));
                        let has_line = tokio::select! {
                            result = read_line_into(&mut read, &mut frame, MAX_ENVELOPE) => match result {
                                Ok(true) => true,
                                Ok(false) => { tracing::debug!("cano encerrou a conexão (EOF)"); lost.notify_one(); return; }
                                Err(error) => {
                                    tracing::warn!(code=%error.code,reason=%error.message,"leitura do cano falhou; conexão dada como perdida");
                                    lost.notify_one(); return;
                                }
                            },
                            _ = tokio::time::sleep_until(deadline) => false,
                            _ = stopping.changed() => return,
                        };
                        if has_line {
                            let parsed_result = parse_envelope(&frame);
                            reset_reusable_buf(&mut frame);
                            let parsed = match parsed_result {
                                Ok(parsed) => parsed,
                                Err(error) => {
                                    tracing::warn!(code=%error.code,reason=%error.message,"leitura do cano falhou; conexão dada como perdida");
                                    lost.notify_one(); return;
                                }
                            };
                            let event = match parsed {
                                ParsedEnvelope::Output(frame) => IoEvent::Line(frame),
                                ParsedEnvelope::OutputInvalidJson => {
                                    tracing::warn!("mensagem da CLI fora do JSON esperado; leitura continua");
                                    continue;
                                }
                                ParsedEnvelope::OutputInvalidEnvelope => {
                                    tracing::warn!("cano_output com envelope inválido; leitor encerrado");
                                    let _ = events.send(IoEvent::End { code:None }).await; return;
                                }
                                ParsedEnvelope::InputAck { operation_id, outcome } => {
                                    if pending.lock().unwrap().remove(&operation_id).is_none() && !timed_out.remove(&operation_id) { continue; }
                                    IoEvent::WriteAck { operation_id, outcome }
                                }
                                ParsedEnvelope::InputAckMissingId => {
                                    tracing::warn!("ACK sem identificador; leitor encerrado");
                                    let _ = events.send(IoEvent::End { code:None }).await; return;
                                }
                                ParsedEnvelope::InputAckInvalidOutcome => {
                                    tracing::warn!("ACK com resultado inválido; leitor encerrado");
                                    let _ = events.send(IoEvent::End { code:None }).await; return;
                                }
                                ParsedEnvelope::Stderr(line) => IoEvent::Stderr(line),
                                ParsedEnvelope::Exit(code) => IoEvent::End { code },
                                ParsedEnvelope::Unknown => {
                                    tracing::warn!("envelope desconhecido do cano; leitor encerrado");
                                    let _ = events.send(IoEvent::End { code:None }).await; return;
                                }
                            };
                            let end = matches!(&event, IoEvent::End { .. });
                            if events.send(event).await.is_err() || end { return; }
                        }
                        let expired = {
                            let mut pending = pending.lock().unwrap();
                            let ids: Vec<_> = pending.iter().filter(|(_, d)| **d <= Instant::now()).map(|(id, _)| id.clone()).collect();
                            for id in &ids { pending.remove(id); }
                            ids
                        };
                        for operation_id in expired {
                            timed_out.insert(operation_id.clone());
                            if events.send(IoEvent::WriteAck { operation_id, outcome: WriteOutcome::Unknown }).await.is_err() { return; }
                        }
                    }
                };
                tokio::select! { _ = work => {}, _ = stop.changed() => {} }
            })
        };
        let writer_task = tokio::spawn(async move {
            let mut stop = stop_rx;
            let work = async {
                let mut used = HashSet::new();
                let mut raw = Vec::new();
                loop {
                    // A conversa sai sempre antes: uma rajada de desenhos não atrasa a mensagem da pessoa.
                    let command = tokio::select! {
                        biased;
                        Some(command) = commands.recv() => command,
                        Some(command) = ui_commands.recv() => command,
                        else => break,
                    };
                    let ephemeral = command.ephemeral;
                    if command.until.is_some_and(|until| Instant::now() >= until) { continue; }
                    if !ephemeral && !used.insert(command.operation_id.clone()) { continue; }
                    let frame = command.frame.to_string();
                    if !command.frame.is_object() || frame.len() > MAX_FRAME {
                        if !ephemeral {
                            let _ = events_tx.send(IoEvent::WriteAck { operation_id: command.operation_id, outcome: WriteOutcome::NotWritten }).await;
                        }
                        continue;
                    }
                    write_input_envelope(&mut raw, &command.operation_id, &frame);
                    if raw.len() > MAX_ENVELOPE + 1 {
                        reset_reusable_buf(&mut raw);
                        if !ephemeral {
                            let _ = events_tx.send(IoEvent::WriteAck { operation_id: command.operation_id, outcome: WriteOutcome::NotWritten }).await;
                        }
                        continue;
                    }
                    if !ephemeral { pending.lock().unwrap().insert(command.operation_id.clone(), Instant::now() + Duration::from_secs(30)); }
                    write_state.lock().unwrap().prepare(command.guard);
                    let write_result = guarded_bytes(&mut write, &raw, &write_state).await;
                    reset_reusable_buf(&mut raw);
                    if let Err((outcome, error)) = write_result {
                        if !ephemeral {
                            pending.lock().unwrap().remove(&command.operation_id);
                            let event = match error {
                                Some(error) => IoEvent::WriteGuardAck { operation_id: command.operation_id, outcome, error },
                                None => IoEvent::WriteAck { operation_id: command.operation_id, outcome },
                            };
                            let _ = events_tx.send(event).await;
                        }
                        if outcome == WriteOutcome::NotWritten { continue; }
                        return;
                    }
                }
            };
            tokio::select! { _ = work => {}, _ = stop.changed() => {}, _ = lost.notified() => {} }
            let _ = write.shutdown().await;
        });
        IoTasks { writer, ui_writer, events, stop, preserve_threads: None, stop_outcome: None, reader_task, writer_task }
    }
}

/// Serializa `cano_input` direto no buffer reutilizável sem alocar `serde_json::Value`.
fn write_input_envelope(out: &mut Vec<u8>, operation_id: &str, frame: &str) {
    out.clear();
    out.reserve(operation_id.len() + frame.len() + 64);
    out.extend_from_slice(br#"{"type":"cano_input","operation_id":"#);
    serde_json::to_writer(&mut *out, operation_id).expect("serializar string em Vec nunca falha");
    out.extend_from_slice(br#","frame":"#);
    serde_json::to_writer(&mut *out, frame).expect("serializar string em Vec nunca falha");
    out.extend_from_slice(b"}\n");
}

enum ParsedEnvelope {
    Output(Value),
    OutputInvalidJson,
    OutputInvalidEnvelope,
    InputAck { operation_id: String, outcome: WriteOutcome },
    InputAckMissingId,
    InputAckInvalidOutcome,
    Stderr(String),
    Exit(Option<i64>),
    Unknown,
}

enum MaybeStr<'a> {
    Str(Cow<'a, str>),
    Other,
}

impl MaybeStr<'_> {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_ref()),
            Self::Other => None,
        }
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for MaybeStr<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MaybeStr<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("qualquer valor JSON") }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> { Ok(MaybeStr::Str(Cow::Borrowed(v))) }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> { Ok(MaybeStr::Str(Cow::Owned(v))) }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> { Ok(MaybeStr::Str(Cow::Owned(v.to_owned()))) }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> { Ok(MaybeStr::Other) }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> { Ok(MaybeStr::Other) }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> { Ok(MaybeStr::Other) }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> { Ok(MaybeStr::Other) }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> { Ok(MaybeStr::Other) }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> { Ok(MaybeStr::Other) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeStr::Other)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeStr::Other)
            }
        }
        deserializer.deserialize_any(V)
    }
}

enum MaybeI64 {
    Num(i64),
    Other,
}

impl MaybeI64 {
    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Other => None,
        }
    }
}

impl<'de> Deserialize<'de> for MaybeI64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MaybeI64;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("qualquer valor JSON") }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> { Ok(MaybeI64::Num(v)) }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> { Ok(i64::try_from(v).map_or(MaybeI64::Other, MaybeI64::Num)) }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> { Ok(MaybeI64::Other) }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> { Ok(MaybeI64::Other) }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> { Ok(MaybeI64::Other) }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> { Ok(MaybeI64::Other) }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> { Ok(MaybeI64::Other) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeI64::Other)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeI64::Other)
            }
        }
        deserializer.deserialize_any(V)
    }
}

enum RawFrame<'a> {
    Str(Cow<'a, str>),
    Obj(Map<String, Value>),
    Other,
}

impl<'de: 'a, 'a> Deserialize<'de> for RawFrame<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = RawFrame<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("string ou objeto JSON") }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> { Ok(RawFrame::Str(Cow::Borrowed(v))) }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> { Ok(RawFrame::Str(Cow::Owned(v))) }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> { Ok(RawFrame::Str(Cow::Owned(v.to_owned()))) }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                Map::deserialize(de::value::MapAccessDeserializer::new(map)).map(RawFrame::Obj)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> { Ok(RawFrame::Other) }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> { Ok(RawFrame::Other) }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> { Ok(RawFrame::Other) }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> { Ok(RawFrame::Other) }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> { Ok(RawFrame::Other) }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> { Ok(RawFrame::Other) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(RawFrame::Other)
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Exige objeto JSON (rejeitando arrays posicionais aceitos pelo `Deserialize` derivado de struct).
struct MapOnly<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for MapOnly<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = MapOnly<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("objeto JSON")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(MapOnly)
            }
        }
        deserializer.deserialize_map(V(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct RawEnvelope<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Option<MaybeStr<'a>>,
    #[serde(default, borrow)]
    frame: Option<RawFrame<'a>>,
    #[serde(default, borrow)]
    operation_id: Option<MaybeStr<'a>>,
    #[serde(default)]
    outcome: Option<Value>,
    #[serde(default, borrow)]
    linha: Option<MaybeStr<'a>>,
    #[serde(default)]
    rc: Option<MaybeI64>,
}

/// Decodifica o envelope do cano sem montar `serde_json::Map` para o invólucro externo.
/// Aceita `cano_output.frame` como string (protocolo v2 padrão) ou já como objeto JSON.
fn parse_envelope(raw: &[u8]) -> Result<ParsedEnvelope, RuntimeError> {
    let scrubbed: Cow<'_, [u8]> = match serde_json::from_slice::<MapOnly<RawEnvelope<'_>>>(raw) {
        Ok(env) => return Ok(interpret_envelope(env.0, raw.len())),
        Err(_) => match hangar_core::json_envelope::scrub_lone_surrogates(raw) {
            Cow::Owned(clean) => Cow::Owned(clean),
            Cow::Borrowed(_) => {
                if serde_json::from_slice::<Value>(raw).is_ok_and(|v| !v.is_object()) {
                    return Err(RuntimeError::new("frame_shape", "linha do cano inválida"));
                }
                return Err(RuntimeError::new("frame_json", "linha do cano inválida"));
            }
        },
    };
    let env = serde_json::from_slice::<MapOnly<RawEnvelope<'_>>>(&scrubbed).map_err(|_| {
        if serde_json::from_slice::<Value>(&scrubbed).is_ok_and(|v| !v.is_object()) {
            RuntimeError::new("frame_shape", "linha do cano inválida")
        } else {
            RuntimeError::new("frame_json", "linha do cano inválida")
        }
    })?.0;
    Ok(interpret_envelope(env, scrubbed.len()))
}

fn interpret_envelope(env: RawEnvelope<'_>, raw_len: usize) -> ParsedEnvelope {
    match env.kind.as_ref().and_then(MaybeStr::as_str) {
        Some("cano_output") => match env.frame {
            Some(RawFrame::Str(raw)) if raw.len() <= MAX_FRAME => match parse_cli_frame(&raw) {
                Some(frame) => ParsedEnvelope::Output(frame),
                None => ParsedEnvelope::OutputInvalidJson,
            },
            // Cabe o envelope além do objeto, por isso a folga em `MAX_FRAME + 64`.
            Some(RawFrame::Obj(map)) if raw_len <= MAX_FRAME + 64 => ParsedEnvelope::Output(Value::Object(map)),
            _ => ParsedEnvelope::OutputInvalidEnvelope,
        },
        Some("cano_input_ack") => {
            let Some(operation_id) = env.operation_id.as_ref().and_then(MaybeStr::as_str) else {
                return ParsedEnvelope::InputAckMissingId;
            };
            let Some(outcome) = env.outcome.and_then(|v| serde_json::from_value::<WriteOutcome>(v).ok()) else {
                return ParsedEnvelope::InputAckInvalidOutcome;
            };
            ParsedEnvelope::InputAck { operation_id: operation_id.to_owned(), outcome }
        }
        Some("cano_stderr") => ParsedEnvelope::Stderr(
            env.linha.as_ref().and_then(MaybeStr::as_str).unwrap_or("").to_owned(),
        ),
        Some("cano_saiu") => ParsedEnvelope::Exit(env.rc.as_ref().and_then(MaybeI64::as_i64)),
        _ => ParsedEnvelope::Unknown,
    }
}

/// Decodifica o JSON de uma linha da CLI em `cano_output`, trocando surrogates UTF-16 soltos
/// por U+FFFD para não descartar `result`, `control_request` nem eco `user`.
fn parse_cli_frame(raw: &str) -> Option<Value> {
    let parsed = match serde_json::from_str::<Value>(raw) {
        Ok(value) => Ok(value),
        Err(err) => match hangar_core::json_envelope::scrub_lone_surrogates(raw.as_bytes()) {
            std::borrow::Cow::Owned(scrubbed) => serde_json::from_slice::<Value>(&scrubbed),
            std::borrow::Cow::Borrowed(_) => Err(err),
        },
    };
    parsed.ok().filter(Value::is_object)
}

/// O `hangar-cano` guarda as linhas cruas da CLI no snapshot; limpa surrogates UTF-16 soltos
/// antes de `CanoSnapshot::parse` e `hydrate`/`reattach` para não quebrar a reconexão.
fn scrub_snapshot_lines(value: &mut Value) {
    let Some(map) = value.as_object_mut() else { return };
    for key in ["init", "ultimo_result", "rate_limit"] {
        if let Some(Value::String(raw)) = map.get_mut(key) {
            scrub_json_string(raw);
        }
    }
    if let Some(Value::Array(items)) = map.get_mut("pendentes") {
        for item in items {
            if let Value::String(raw) = item {
                scrub_json_string(raw);
            }
        }
    }
}

fn scrub_json_string(raw: &mut String) {
    if let std::borrow::Cow::Owned(bytes) = hangar_core::json_envelope::scrub_lone_surrogates(raw.as_bytes())
        && let Ok(clean) = String::from_utf8(bytes)
    {
        *raw = clean;
    }
}
