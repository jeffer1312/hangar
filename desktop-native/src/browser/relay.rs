//! Tela remota do navegador no celular, servida pelo app nativo: o backend (`navsock.py`) abre `GET /cdp` como
//! abriria a porta de depuração do Electron, e aqui só passa a lista fechada de comandos que ele usa. Sem porta de
//! depuração, nada além disso chega ao WebView2.
use std::{collections::VecDeque, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::Duration};

use futures::channel::oneshot;
use serde_json::{Value, json};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpStream, sync::Notify};

use super::server::{Request, respond};
use crate::ws::{self, Error};

/// O que o `navsock` manda. Fica de fora o que lê a página (`Runtime.evaluate`) e a emulação, que é do controlador.
pub const RELAYED: [&str; 14] = [
    "Page.enable",
    "Page.startScreencast",
    "Page.stopScreencast",
    "Page.screencastFrameAck",
    "Page.captureScreenshot",
    "Page.navigate",
    "Page.getFrameTree",
    "Page.getNavigationHistory",
    "Page.navigateToHistoryEntry",
    "Page.reload",
    "Page.stopLoading",
    "Input.dispatchMouseEvent",
    "Input.insertText",
    "Input.dispatchKeyEvent",
];
/// Eventos que o espectador recebe.
pub const WATCHED: [&str; 5] = [
    "Page.screencastFrame",
    "Page.frameNavigated",
    "Page.navigatedWithinDocument",
    "Page.frameStartedLoading",
    "Page.frameStoppedLoading",
];
/// Quadros esperando a escrita no socket; o mais velho sai quando chega um novo.
const QUEUE: usize = 4;
/// Fila dedicada a eventos de controle/navegação (`Page.frameNavigated`, `Detached`, etc.), separada dos quadros para
/// que rajadas de screencast nunca descartem troca de URL ou fechamento.
const CONTROL_QUEUE: usize = 64;
/// O `Page.captureScreenshot` do `navsock` espera 20 s; a resposta daqui não pode desistir antes dele.
const REPLY_SECS: u64 = 25;
/// `reason` do `Inspector.detached` quando outro aparelho assume; o `navsock` o traduz para a tela.
pub const REPLACED: &str = "replaced_by_another_viewer";
const CLOSED: &str = "target_closed";

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub enum ViewerEvent {
    /// Evento CDP pronto para o socket; `frame` é o `sessionId` quando é um quadro do screencast.
    Cdp { text: String, frame: Option<i64> },
    /// Fim da tela remota com o motivo.
    Detached(&'static str),
}

/// Fila FIFO de eventos de controle/navegação com prioridade de descarte: preserva estritamente a ordem relativa
/// entre `Page.frameNavigated`, `"hangar-tab"`, `Page.navigatedWithinDocument` e carregamento, mas em caso de estouro
/// descarta primeiro eventos não prioritários (subframes/loading) antes de tocar navegações do quadro principal;
/// `detached` fica em slot próprio e nunca sofre evicção.
struct ControlQueue {
    events: VecDeque<(bool, String)>,
    detached: Option<&'static str>,
    closed: bool,
}

struct ControlChannel {
    queue: Mutex<ControlQueue>,
    notify: Notify,
}

impl ControlChannel {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(ControlQueue { events: VecDeque::new(), detached: None, closed: false }),
            notify: Notify::new(),
        })
    }

    fn push(&self, priority: bool, text: String) {
        let mut q = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if q.closed { return; }
        if q.events.len() >= CONTROL_QUEUE {
            if let Some(ix) = q.events.iter().position(|(p, _)| !*p) {
                q.events.remove(ix);
            } else {
                q.events.pop_front();
            }
        }
        q.events.push_back((priority, text));
        drop(q);
        self.notify.notify_one();
    }

    fn detach(&self, reason: &'static str) {
        let mut q = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        q.detached.get_or_insert(reason);
        q.closed = true;
        drop(q);
        self.notify.notify_waiters();
    }

    fn close(&self) {
        let mut q = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        q.closed = true;
        drop(q);
        self.notify.notify_waiters();
    }

    fn try_pop(&self) -> Result<ViewerEvent, async_channel::TryRecvError> {
        let mut q = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, text)) = q.events.pop_front() {
            return Ok(ViewerEvent::Cdp { text, frame: None });
        }
        if let Some(reason) = q.detached.take() {
            return Ok(ViewerEvent::Detached(reason));
        }
        if q.closed { Err(async_channel::TryRecvError::Closed) } else { Err(async_channel::TryRecvError::Empty) }
    }

    async fn recv(&self) -> Result<ViewerEvent, ()> {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            match self.try_pop() {
                Ok(ev) => return Ok(ev),
                Err(async_channel::TryRecvError::Closed) => return Err(()),
                Err(async_channel::TryRecvError::Empty) => notified.await,
            }
        }
    }

    #[cfg(test)]
    fn is_closed(&self) -> bool {
        let q = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        q.closed && q.events.is_empty() && q.detached.is_none()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        let q = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        q.events.is_empty() && q.detached.is_none()
    }
}

/// Quem está olhando a tela remota de um navegador. Só um por vez: o WebView2 tem uma sessão CDP só.
pub struct Viewer {
    pub id: u64,
    /// Fila curta dos quadros de screencast (`force_send` descarta o mais velho e devolve o `sessionId` para ack).
    pub frames: async_channel::Sender<ViewerEvent>,
    /// Fila FIFO única de controle/navegação com descarte prioritário de subframes/loading e slot imune para `Detached`.
    control: Arc<ControlChannel>,
}

impl Drop for Viewer {
    fn drop(&mut self) { self.control.close(); }
}

/// Lado leitor das filas de um `Viewer` (controle em ordem FIFO com prioridade sobre quadros).
pub struct ViewerStream {
    pub frames: async_channel::Receiver<ViewerEvent>,
    control: Arc<ControlChannel>,
}

impl ViewerStream {
    #[cfg(test)]
    pub fn try_recv(&self) -> Result<ViewerEvent, async_channel::TryRecvError> {
        match self.control.try_pop() {
            Ok(ev) => Ok(ev),
            Err(_) => self.frames.try_recv(),
        }
    }

    #[cfg(test)]
    pub fn is_closed(&self) -> bool { self.control.is_closed() && self.frames.is_closed() }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool { self.control.is_empty() && self.frames.is_empty() }
}

impl Viewer {
    pub fn pair(id: u64) -> (Self, ViewerStream) { Self::pair_with_cap(id, QUEUE) }

    fn pair_with_cap(id: u64, frame_cap: usize) -> (Self, ViewerStream) {
        let (frames, frames_rx) = async_channel::bounded(frame_cap);
        let control = ControlChannel::new();
        (Self { id, frames, control: control.clone() }, ViewerStream { frames: frames_rx, control })
    }

    /// Entrega um evento. Quadros vão para `frames` (devolvendo o `sessionId` descartado para ack);
    /// eventos de navegação e controle mantêm ordem FIFO estrita em `control`, preservando navegações do quadro
    /// principal (`Page.frameNavigated` sem `parentId` e `Page.navigatedWithinDocument`) em caso de estouro.
    pub fn deliver(&self, method: &str, params: &Value) -> Option<i64> {
        if method == "Page.screencastFrame" {
            deliver(&self.frames, method, params)
        } else {
            let text = json!({"method": method, "params": params}).to_string();
            let is_main_nav = (method == "Page.frameNavigated"
                && params["frame"]["parentId"].as_str().is_none_or(str::is_empty)
                && params["frame"]["parentId"].as_i64().is_none()
                && !params["frame"]["parentId"].as_bool().unwrap_or(false))
                || method == "Page.navigatedWithinDocument";
            self.control.push(is_main_nav, text);
            None
        }
    }

    /// Avisa o motivo e solta o canal; a tarefa do socket fecha depois de escrever o aviso.
    pub fn detach(self, reason: &'static str) { self.control.detach(reason); }
}

/// `Viewer::deliver` para quem só tem o canal (a thread do pipe no Linux).
pub fn deliver(events: &async_channel::Sender<ViewerEvent>, method: &str, params: &Value) -> Option<i64> {
    let frame = frame_id(method, params);
    let text = json!({"method": method, "params": params}).to_string();
    match events.force_send(ViewerEvent::Cdp { text, frame }) {
        Ok(Some(ViewerEvent::Cdp { frame, .. })) => frame,
        Ok(_) => None,
        Err(_) => frame,
    }
}

/// `sessionId` de um quadro do screencast; `None` para os outros eventos.
pub fn frame_id(method: &str, params: &Value) -> Option<i64> {
    (method == "Page.screencastFrame").then(|| params["sessionId"].as_i64()).flatten()
}

fn detached(reason: &str) -> String { json!({"method": "Inspector.detached", "params": {"reason": reason}}).to_string() }

/// Guarda o último pedido de screencast do celular: a aba que entra na tela repete o mesmo, no tamanho do aparelho.
pub fn remember(slot: &mut Option<Value>, method: &str, params: &Value) {
    match method {
        "Page.startScreencast" => *slot = Some(params.clone()),
        "Page.stopScreencast" => *slot = None,
        _ => {}
    }
}

/// `Page.frameNavigated` do quadro principal (sem `parentId`) com o endereço da aba que entrou: o celular troca a barra
/// sem esperar a página navegar.
pub fn navigated(url: &str) -> Value { json!({"frame": {"id": "hangar-tab", "url": url}, "type": "Navigation"}) }

/// `GET /cdp` com token já conferido: registra o espectador, completa o upgrade e repassa até alguém fechar.
pub async fn serve(mut stream: TcpStream, ws_key: &str, key: String, requests: async_channel::Sender<Request>) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (viewer, received) = Viewer::pair(id);
    let (tx, rx) = oneshot::channel();
    if requests.send(Request::Watch { key: key.clone(), viewer, reply: tx }).await.is_err() {
        return respond(&mut stream, 500, "erro: o app nativo esta fechando").await;
    }
    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(text))) => return respond(&mut stream, 404, &text).await,
        _ => return respond(&mut stream, 500, "erro: o app nao respondeu").await,
    }
    let accept = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        ws::accept_key(ws_key));
    if tokio::io::AsyncWriteExt::write_all(&mut stream, accept.as_bytes()).await.is_ok()
        && let Err(e) = pump(&mut stream, &key, received, &requests).await {
        eprintln!("[nav] tela remota de {key} caiu: {e}");
    }
    let _ = requests.send(Request::Unwatch { key, id }).await;
}

/// Laço do socket: comandos do backend para a interface, respostas e eventos de volta.
async fn pump(stream: &mut (impl AsyncRead + AsyncWrite + Unpin), key: &str, events: ViewerStream,
    requests: &async_channel::Sender<Request>) -> Result<(), Error> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (answer, answers) = async_channel::unbounded::<String>();
    let mut message = ws::Message::default();
    loop {
        let frame = {
            // A leitura parcial sobrevive enquanto saem quadros e respostas.
            let next = ws::read_client_frame(&mut reader);
            tokio::pin!(next);
            loop {
                tokio::select! {
                    biased;
                    frame = &mut next => break frame?,
                    event = events.control.recv() => {
                        let reason = match event {
                            Ok(ViewerEvent::Cdp { text, .. }) => { ws::write_server_frame(&mut writer, 1, text.as_bytes()).await?; continue; }
                            Ok(ViewerEvent::Detached(reason)) => reason,
                            // O painel caiu sem avisar (o app está saindo).
                            Err(_) => CLOSED,
                        };
                        ws::write_server_frame(&mut writer, 1, detached(reason).as_bytes()).await?;
                        return ws::write_server_frame(&mut writer, 8, &1000u16.to_be_bytes()).await;
                    }
                    Ok(text) = answers.recv() => ws::write_server_frame(&mut writer, 1, text.as_bytes()).await?,
                    Ok(ViewerEvent::Cdp { text, .. }) = events.frames.recv() => {
                        ws::write_server_frame(&mut writer, 1, text.as_bytes()).await?;
                    }
                }
            }
        };
        match frame.opcode {
            8 => { let _ = ws::write_server_frame(&mut writer, 8, &frame.data).await; return Ok(()); }
            9 => ws::write_server_frame(&mut writer, 10, &frame.data).await?,
            10 => {}
            _ => if let Some(bytes) = message.push(frame)?
                && let Some(refused) = call(&bytes, key, requests, &answer).await {
                ws::write_server_frame(&mut writer, 1, refused.as_bytes()).await?;
            },
        }
    }
}

/// Manda o comando à interface sem esperar a resposta, que chega pela fila `answer`: um print lento não pode
/// atrasar o toque seguinte. Devolve a resposta na hora quando o comando é recusado aqui.
async fn call(bytes: &[u8], key: &str, requests: &async_channel::Sender<Request>, answer: &async_channel::Sender<String>) -> Option<String> {
    let Ok(v) = serde_json::from_slice::<Value>(bytes) else { return None };
    let id = v["id"].clone();
    let error = |message: String| Some(json!({"id": id, "error": {"code": -32601, "message": message}}).to_string());
    let method = v["method"].as_str().unwrap_or_default().to_owned();
    if !RELAYED.contains(&method.as_str()) { return error(format!("{method} fora do repasse do app nativo")); }
    let params = if v["params"].is_object() { v["params"].clone() } else { json!({}) };
    if method == "Page.navigate" {
        let valid_url = params["url"].as_str().is_some_and(|raw| {
            !raw.chars().any(char::is_control)
                && url::Url::parse(raw).ok().is_some_and(|u| {
                    matches!(u.scheme(), "http" | "https")
                        && u.host_str().is_some()
                        && u.username().is_empty()
                        && u.password().is_none()
                })
        });
        if !valid_url {
            return error("Page.navigate aceita apenas endereços http:// ou https://".into());
        }
    }
    let (tx, rx) = oneshot::channel();
    if requests.send(Request::Cdp { key: key.to_owned(), method, params, reply: tx }).await.is_err() {
        return error("o app nativo esta fechando".into());
    }
    let answer = answer.clone();
    tokio::spawn(async move {
        // O espectador saiu: largar o `rx` avisa a interface, que para de esperar o print.
        let waited = tokio::select! {
            waited = tokio::time::timeout(Duration::from_secs(REPLY_SECS), rx) => waited,
            () = answer.closed() => return,
        };
        let reply = match waited {
            Ok(Ok(Ok(result))) => json!({"id": id, "result": result}),
            Ok(Ok(Err(message))) => json!({"id": id, "error": {"code": -32000, "message": message}}),
            _ => json!({"id": id, "error": {"code": -32000, "message": "o navegador nao respondeu"}}),
        };
        let _ = answer.send(reply.to_string()).await;
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Quadro de texto como o cliente manda: mascarado (máscara zero, o que mantém os bytes legíveis no teste).
    fn client_text(text: &str) -> Vec<u8> {
        assert!(text.len() <= u16::MAX as usize);
        let mut wire = vec![0x81];
        if text.len() < 126 { wire.push(0x80 | text.len() as u8); }
        else { wire.push(0xfe); wire.extend_from_slice(&(text.len() as u16).to_be_bytes()); }
        wire.extend_from_slice(&[0, 0, 0, 0]);
        wire.extend_from_slice(text.as_bytes());
        wire
    }

    async fn server_text(socket: &mut (impl AsyncRead + Unpin)) -> (u8, Value) {
        let mut head = [0; 2];
        socket.read_exact(&mut head).await.unwrap();
        assert_eq!(head[1] & 128, 0, "servidor nunca mascara");
        let len = match head[1] & 127 { 126 => usize::from(socket.read_u16().await.unwrap()), n => usize::from(n) };
        let mut data = vec![0; len];
        socket.read_exact(&mut data).await.unwrap();
        (head[0] & 15, serde_json::from_slice(&data).unwrap_or(Value::Null))
    }

    #[test]
    fn the_last_screencast_request_is_remembered_and_stop_forgets_it() {
        let mut slot = None;
        let start = json!({"format": "jpeg", "quality": 45, "maxWidth": 390, "maxHeight": 390, "everyNthFrame": 5});
        remember(&mut slot, "Page.startScreencast", &start);
        assert_eq!(slot, Some(start.clone()));
        remember(&mut slot, "Input.dispatchMouseEvent", &json!({"type": "mousePressed"}));
        assert_eq!(slot, Some(start), "outros comandos não mexem no pedido guardado");
        remember(&mut slot, "Page.stopScreencast", &json!({}));
        assert_eq!(slot, None);
    }

    #[test]
    fn a_synthetic_navigation_is_the_main_frame_with_the_new_address() {
        let params = navigated("https://example.test/b");
        assert_eq!(params["frame"]["url"], "https://example.test/b");
        assert!(params["frame"]["parentId"].is_null(), "o servidor só troca a barra com o quadro principal");
    }

    #[test]
    fn displaced_frame_is_handed_back_for_ack() {
        let (viewer, received) = Viewer::pair_with_cap(1, 1);
        assert_eq!(viewer.deliver("Page.screencastFrame", &json!({"sessionId": 7})), None);
        // Fila de quadros cheia: o quadro 7 sai, e quem chamou confirma o 7.
        assert_eq!(viewer.deliver("Page.screencastFrame", &json!({"sessionId": 8})), Some(7));
        // Evento de navegação principal + SPA mantêm ordem FIFO estrita e sobrevivem a rajada de >64 eventos de iframes.
        assert_eq!(viewer.deliver("Page.frameNavigated", &json!({"frame": {"url": "http://a.test/login"}})), None);
        assert_eq!(viewer.deliver("Page.navigatedWithinDocument", &json!({"frameId": "main", "url": "http://a.test/dashboard"})), None);
        assert_eq!(viewer.deliver("Page.screencastFrame", &json!({"sessionId": 9})), Some(8));
        for i in 0..80 {
            assert_eq!(viewer.deliver("Page.frameNavigated", &json!({"frame": {"id": format!("sub-{i}"), "parentId": "main", "url": "http://iframe.test/"}})), None);
            assert_eq!(viewer.deliver("Page.frameStartedLoading", &json!({"frameId": format!("sub-{i}")})), None);
        }
        assert!(matches!(received.control.try_pop(), Ok(ViewerEvent::Cdp { ref text, frame: None }) if text.contains("http://a.test/login")));
        assert!(matches!(received.control.try_pop(), Ok(ViewerEvent::Cdp { ref text, frame: None }) if text.contains("http://a.test/dashboard")));
        assert!(matches!(received.frames.try_recv(), Ok(ViewerEvent::Cdp { frame: Some(9), .. })));
        drop(received);
        assert_eq!(viewer.deliver("Page.screencastFrame", &json!({"sessionId": 10})), Some(10));
        assert_eq!(viewer.deliver("Page.frameNavigated", &json!({})), None);
    }

    #[tokio::test]
    async fn relays_allowed_refuses_others_and_closes_with_reason() {
        let (mut client, mut server) = tokio::io::duplex(64 * 1024);
        let (requests, ui) = async_channel::unbounded();
        let (viewer, received) = Viewer::pair(1);
        let relay = tokio::spawn(async move { pump(&mut server, "s::a", received, &requests).await });

        client.write_all(&client_text(r#"{"id":1,"method":"Runtime.evaluate","params":{}}"#)).await.unwrap();
        let (_, refused) = server_text(&mut client).await;
        assert_eq!(refused["id"], 1);
        assert!(refused["error"]["message"].as_str().unwrap().contains("Runtime.evaluate"));

        client.write_all(&client_text(r#"{"id":2,"method":"Page.enable"}"#)).await.unwrap();
        let Ok(Request::Cdp { key, method, params, reply }) = ui.recv().await else { panic!("esperava Cdp") };
        assert_eq!((key.as_str(), method.as_str(), params), ("s::a", "Page.enable", json!({})));
        reply.send(Ok(json!({}))).unwrap();
        assert_eq!(server_text(&mut client).await.1, json!({"id": 2, "result": {}}));

        assert_eq!(viewer.deliver("Page.screencastFrame", &json!({"sessionId": 3, "data": "x"})), None);
        let (_, frame) = server_text(&mut client).await;
        assert_eq!((frame["method"].as_str(), frame["params"]["sessionId"].as_i64()), (Some("Page.screencastFrame"), Some(3)));

        viewer.detach(REPLACED);
        let (_, gone) = server_text(&mut client).await;
        assert_eq!(gone, json!({"method": "Inspector.detached", "params": {"reason": REPLACED}}));
        assert_eq!(server_text(&mut client).await.0, 8);
        assert!(relay.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn dropped_viewer_reads_as_closed_target() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let (requests, _ui) = async_channel::unbounded();
        let (viewer, received) = Viewer::pair(1);
        let relay = tokio::spawn(async move { pump(&mut server, "s::a", received, &requests).await });
        drop(viewer);
        assert_eq!(server_text(&mut client).await.1["params"]["reason"], CLOSED);
        assert_eq!(server_text(&mut client).await.0, 8);
        assert!(relay.await.unwrap().is_ok());
    }

    async fn bounded_text(client: &mut (impl AsyncRead + Unpin)) -> (u8, Value) {
        tokio::time::timeout(Duration::from_secs(2), server_text(client)).await.expect("o repasse precisa responder")
    }

    #[tokio::test]
    async fn every_remote_command_crosses_the_pump_and_other_methods_do_not() {
        let (mut client, mut server) = tokio::io::duplex(64 * 1024);
        let (requests, ui) = async_channel::unbounded();
        let (viewer, received) = Viewer::pair(1);
        let relay = tokio::spawn(async move { pump(&mut server, "proof::native", received, &requests).await });
        let allowed = [
            ("Page.enable", json!({})),
            ("Page.startScreencast", json!({"format": "jpeg", "quality": 45, "maxWidth": 390, "maxHeight": 390, "everyNthFrame": 5})),
            ("Page.stopScreencast", json!({})),
            ("Page.screencastFrameAck", json!({"sessionId": 1})),
            ("Page.captureScreenshot", json!({"format": "jpeg", "quality": 55})),
            ("Page.navigate", json!({"url": "http://localhost:3000/convenios"})),
            ("Page.getFrameTree", json!({})),
            ("Page.getNavigationHistory", json!({})),
            ("Page.navigateToHistoryEntry", json!({"entryId": 2})),
            ("Page.reload", json!({})),
            ("Page.stopLoading", json!({})),
            ("Input.dispatchMouseEvent", json!({"type": "mousePressed", "x": 400, "y": 300, "button": "left", "clickCount": 1})),
            ("Input.insertText", json!({"text": "ação 🎯"})),
            ("Input.dispatchKeyEvent", json!({"type": "keyDown", "key": "Backspace", "code": "Backspace", "windowsVirtualKeyCode": 8, "modifiers": 0})),
        ];
        for (index, (method, params)) in allowed.into_iter().enumerate() {
            let id = index + 1;
            client.write_all(&client_text(&json!({"id": id, "method": method, "params": params}).to_string())).await.unwrap();
            let Request::Cdp { key, method: received, params: payload, reply } = tokio::time::timeout(Duration::from_secs(2), ui.recv()).await.unwrap().unwrap()
                else { panic!("esperava comando CDP") };
            assert_eq!((key.as_str(), received.as_str(), payload), ("proof::native", method, params));
            reply.send(Ok(json!({"accepted": id}))).unwrap();
            assert_eq!(bounded_text(&mut client).await.1, json!({"id": id, "result": {"accepted": id}}));
        }
        for bad_url in ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,hi", "http://user:pass@example.test/", ""] {
            client.write_all(&client_text(&json!({"id": 98, "method": "Page.navigate", "params": {"url": bad_url}}).to_string())).await.unwrap();
            let refused = bounded_text(&mut client).await.1;
            assert_eq!(refused["id"], json!(98));
            assert_eq!(refused["error"]["code"], json!(-32601));
            assert!(ui.is_empty());
        }
        for method in ["Runtime.evaluate", "Emulation.setDeviceMetricsOverride", "Browser.close", "Target.attachToTarget", ""] {
            client.write_all(&client_text(&json!({"id": 99, "method": method}).to_string())).await.unwrap();
            let refused = bounded_text(&mut client).await.1;
            assert_eq!(refused, json!({"id": 99, "error": {"code": -32601, "message": format!("{method} fora do repasse do app nativo")}}));
            assert!(ui.is_empty());
        }
        let chromium: Value = serde_json::from_str(include_str!("../../../backend/tests/fixtures/contract/remote-browser/chromium.json")).unwrap();
        for (method, params) in [
            ("Page.screencastFrame", chromium["frame"].clone()),
            ("Page.frameNavigated", json!({"frame": {"id": "main", "url": "http://example.test/"}})),
            ("Page.navigatedWithinDocument", json!({"frameId": "main", "url": "http://example.test/#detalhe"})),
            ("Page.frameStartedLoading", json!({"frameId": "main"})),
            ("Page.frameStoppedLoading", json!({"frameId": "main"})),
        ] {
            assert_eq!(viewer.deliver(method, &params), None);
            assert_eq!(bounded_text(&mut client).await.1, json!({"method": method, "params": params}));
        }
        drop(viewer);
        assert_eq!(bounded_text(&mut client).await.1, json!({"method": "Inspector.detached", "params": {"reason": "target_closed"}}));
        assert_eq!(bounded_text(&mut client).await.0, 8);
        assert!(tokio::time::timeout(Duration::from_secs(2), relay).await.unwrap().unwrap().is_ok());
    }

    #[tokio::test]
    async fn pending_screenshot_does_not_hold_mouse_unicode_or_key_responses() {
        let (mut client, mut server) = tokio::io::duplex(64 * 1024);
        let (requests, ui) = async_channel::unbounded();
        let (viewer, received) = Viewer::pair(1);
        let relay = tokio::spawn(async move { pump(&mut server, "proof::native", received, &requests).await });
        client.write_all(&client_text(r#"{"id":1,"method":"Page.captureScreenshot"}"#)).await.unwrap();
        let Request::Cdp { reply: screenshot, .. } = tokio::time::timeout(Duration::from_secs(2), ui.recv()).await.unwrap().unwrap()
            else { panic!("esperava captura") };
        for (id, method, params) in [
            (2, "Input.dispatchMouseEvent", json!({"type": "mouseReleased", "button": "left", "x": 800, "y": 0})),
            (3, "Input.insertText", json!({"text": "ação 🎯"})),
            (4, "Input.dispatchKeyEvent", json!({"type": "keyDown", "key": "Enter", "windowsVirtualKeyCode": 13, "modifiers": 2})),
        ] {
            client.write_all(&client_text(&json!({"id": id, "method": method, "params": params}).to_string())).await.unwrap();
            let Request::Cdp { method: received, params: payload, reply, .. } = tokio::time::timeout(Duration::from_secs(2), ui.recv()).await.unwrap().unwrap()
                else { panic!("esperava input enquanto o print aguarda") };
            assert_eq!((received.as_str(), payload), (method, params));
            reply.send(Ok(json!({}))).unwrap();
            assert_eq!(bounded_text(&mut client).await.1, json!({"id": id, "result": {}}));
        }
        screenshot.send(Ok(json!({"data": "completed-later"}))).unwrap();
        assert_eq!(bounded_text(&mut client).await.1, json!({"id": 1, "result": {"data": "completed-later"}}));
        drop(viewer);
        assert_eq!(bounded_text(&mut client).await.1["params"]["reason"], "target_closed");
        assert_eq!(bounded_text(&mut client).await.0, 8);
        assert!(tokio::time::timeout(Duration::from_secs(2), relay).await.unwrap().unwrap().is_ok());
    }

    #[tokio::test]
    async fn a_viewer_that_left_stops_waiting_for_the_screenshot() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let (requests, ui) = async_channel::unbounded();
        let (_viewer, received) = Viewer::pair(1);
        let relay = tokio::spawn(async move { pump(&mut server, "proof::native", received, &requests).await });
        client.write_all(&client_text(r#"{"id":1,"method":"Page.captureScreenshot"}"#)).await.unwrap();
        let Request::Cdp { mut reply, .. } = tokio::time::timeout(Duration::from_secs(5), ui.recv()).await.unwrap().unwrap()
            else { panic!("esperava captura") };
        drop(client);
        tokio::time::timeout(Duration::from_secs(5), reply.cancellation()).await.expect("a espera do print continuou");
        assert!(tokio::time::timeout(Duration::from_secs(5), relay).await.unwrap().unwrap().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn screenshot_response_waits_twenty_five_seconds_and_drops_the_expired_reply() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let (requests, ui) = async_channel::unbounded();
        let (viewer, received) = Viewer::pair(1);
        let relay = tokio::spawn(async move { pump(&mut server, "proof::native", received, &requests).await });
        let since = tokio::time::Instant::now();
        client.write_all(&client_text(r#"{"id":1,"method":"Page.captureScreenshot"}"#)).await.unwrap();
        let Request::Cdp { reply, .. } = tokio::time::timeout(Duration::from_secs(2), ui.recv()).await.unwrap().unwrap()
            else { panic!("esperava captura") };
        let response = tokio::time::timeout(Duration::from_secs(27), server_text(&mut client)).await.unwrap().1;
        assert!(since.elapsed() >= Duration::from_secs(25));
        assert_eq!(response, json!({"id": 1, "error": {"code": -32000, "message": "o navegador nao respondeu"}}));
        assert!(reply.send(Ok(json!({}))).is_err());
        drop(viewer);
        assert_eq!(bounded_text(&mut client).await.1["params"]["reason"], "target_closed");
        assert_eq!(bounded_text(&mut client).await.0, 8);
        assert!(tokio::time::timeout(Duration::from_secs(2), relay).await.unwrap().unwrap().is_ok());
    }
}
