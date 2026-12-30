//! Navegador do painel lateral: barra com voltar, avançar, recarregar e endereço, e a página embaixo.
//! O comportamento da barra (Enter navega, Esc desiste e devolve à página) vem do Zeron (MIT, crates/ui/src/browser/view.rs).
use std::{cell::{Cell, RefCell}, rc::Rc};

use super::*;
use crate::appearance::SideTab;
use crate::browser::{DownloadSink, Engine, Pointer, TabRoom, model, tabs::{MAX_TABS, TabId, TabSet}};

mod nav_route;
#[cfg(not(target_os = "macos"))]
mod pick;

/// Por que o agente está parado: o botão Pausar ou a pessoa mexendo na página (Assumir, clique, tecla).
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy, PartialEq)]
enum Pause { Asked, TookOver }

/// Faixa "agente no controle": some este tempo depois do último verbo terminar.
#[cfg(not(target_os = "macos"))]
const AGENT_LINGER: std::time::Duration = std::time::Duration::from_secs(2);

/// Quem pediu a navegação: só a pessoa leva o foco à página e troca o endereço que ela está digitando.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum By { User, Agent }
/// Tempo escondida e parada até a página deixar de compor (Windows) ou congelar JS/timers (Linux).
#[cfg(not(target_os = "macos"))]
const SLEEP_AFTER: std::time::Duration = std::time::Duration::from_secs(10);
/// Tempo para a WebView acordada voltar a compor antes do verbo.
#[cfg(target_os = "windows")]
const WAKE_SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

/// Pedido do painel ao `Hangar`: o print da página, ou o elemento escolhido com a foto dele, vai para o compositor da
/// sessão.
pub(super) enum PanelEvent {
    Shot { key: String, bytes: Vec<u8> },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Element { key: String, element: crate::context_refs::Element, png: Option<Vec<u8>> },
    /// O motor vai nascer com o proxy em erro: o `Hangar` relê o proxy (do agente, se `agent`) e chama `proxy_reread`.
    #[cfg(target_os = "linux")]
    RefreshProxy { key: String, agent: bool },
    /// A última aba fechou: o navegador da sessão sai, pelo mesmo caminho do verbo `close`.
    Close { key: String },
    /// Abrir a URL atual no navegador do sistema (com túnel automático quando a sessão é de outra máquina).
    OpenOut { key: String, url: String },
    /// Abrir no Ardia e mandar automaticamente para o agente acompanhar a aba ativa do usuário.
    ArdiaCowatch { key: String, url: Option<String> },
    /// "Marcar antes" (`before`) ou "Comparar" (`!before`): o par de prints do dono, sem passar pelo agente.
    VisualMark { key: String, before: bool },
    /// Destacar o navegador embutido em janela própria ou encaixá-lo de volta no painel (Linux).
    #[cfg(target_os = "linux")]
    TogglePopout { key: String },
}

#[cfg(all(test, not(target_os = "macos")))]
mod remote_viewer_tests {
    use super::BrowserPanel;
    use crate::{browser::{relay, server::Request}, ws::{TextEvent, TextSocket}};
    use gpui::TestAppContext;
    use serde_json::json;
    use std::{rc::Rc, time::Duration};
    use tokio::io::AsyncReadExt;

    struct ViewerServer {
        runtime: tokio::runtime::Runtime,
        api: crate::api::Api,
        requests: async_channel::Receiver<Request>,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        task: Option<tokio::task::JoinHandle<()>>,
    }

    impl ViewerServer {
        fn new() -> Self {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let listener = { let _entered = runtime.enter(); tokio::net::TcpListener::from_std(listener).unwrap() };
            let api = { let _entered = runtime.enter(); crate::api::Api::new(&format!("http://{address}"), "viewer-proof").unwrap() };
            let (sent, requests) = async_channel::unbounded();
            let (stop, mut stopped) = tokio::sync::oneshot::channel();
            let task = runtime.spawn(async move {
                let mut sockets = tokio::task::JoinSet::new();
                loop {
                    tokio::select! {
                        _ = &mut stopped => break,
                        accepted = listener.accept() => {
                            let (mut stream, _) = accepted.unwrap();
                            let sent = sent.clone();
                            sockets.spawn(async move {
                                let head = tokio::time::timeout(Duration::from_secs(2), async {
                                    let mut bytes = Vec::new();
                                    while !bytes.ends_with(b"\r\n\r\n") {
                                        assert!(bytes.len() < 16 * 1024);
                                        bytes.push(stream.read_u8().await.unwrap());
                                    }
                                    String::from_utf8(bytes).unwrap()
                                }).await.unwrap();
                                let ws_key = head.lines().filter_map(|line| line.split_once(':'))
                                    .find_map(|(name, value)| name.eq_ignore_ascii_case("sec-websocket-key").then(|| value.trim().to_owned())).unwrap();
                                relay::serve(stream, &ws_key, "proof::native".into(), sent).await;
                            });
                        }
                        Some(result) = sockets.join_next() => result.unwrap(),
                    }
                }
                sockets.abort_all();
                while let Some(result) = sockets.join_next().await {
                    if let Err(error) = result { assert!(error.is_cancelled()); }
                }
            });
            Self { runtime, api, requests, stop: Some(stop), task: Some(task) }
        }

        fn socket(&self) -> TextSocket { TextSocket::open(self.runtime.handle(), &self.api, "/cdp?chave=proof%3A%3Anative", "viewer-proof".into()) }

        fn receive<T>(&self, channel: &async_channel::Receiver<T>) -> T {
            self.runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), channel.recv()).await.unwrap().ok().unwrap() })
        }
    }

    impl Drop for ViewerServer {
        fn drop(&mut self) {
            if let Some(stop) = self.stop.take() { let _ = stop.send(()); }
            if let Some(task) = self.task.take() {
                self.runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), task).await.unwrap().unwrap(); });
            }
        }
    }

    #[gpui::test]
    fn registered_viewers_replace_on_the_wire_and_late_unwatch_preserves_the_new_channel(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let server = ViewerServer::new();
        let first = server.socket();
        let first_events = first.events();
        let Request::Watch { viewer, reply, .. } = server.receive(&server.requests) else { panic!("esperava espectador") };
        let first_id = viewer.id;
        // A prontidão do motor pertence ao ensaio externo; aqui começa a posse do espectador já registrado.
        panel.read_with(cx, |panel, _| panel.take_viewer(viewer));
        reply.send(Ok(())).unwrap();
        assert!(matches!(server.receive(&first_events), Ok(TextEvent::Connected)));
        let second = server.socket();
        let second_events = second.events();
        let Request::Watch { viewer, reply, .. } = server.receive(&server.requests) else { panic!("esperava novo espectador") };
        let second_id = viewer.id;
        assert_ne!(first_id, second_id);
        panel.read_with(cx, |panel, _| panel.take_viewer(viewer));
        reply.send(Ok(())).unwrap();
        assert!(matches!(server.receive(&second_events), Ok(TextEvent::Connected)));
        let Ok(TextEvent::Text(detached)) = server.receive(&first_events) else { panic!("esperava motivo da substituição") };
        assert_eq!(serde_json::from_str::<serde_json::Value>(&detached).unwrap(), json!({"method": "Inspector.detached", "params": {"reason": "replaced_by_another_viewer"}}));
        assert!(matches!(server.receive(&first_events), Ok(TextEvent::Closed)));
        let Request::Unwatch { id, .. } = server.receive(&server.requests) else { panic!("esperava saída do antigo") };
        assert_eq!(id, first_id);
        let chromium: serde_json::Value = serde_json::from_str(include_str!("../../../backend/tests/fixtures/contract/remote-browser/chromium.json")).unwrap();
        panel.read_with(cx, |panel, _| {
            panel.unwatch(id);
            assert_eq!(panel.viewer.borrow().as_ref().unwrap().id, second_id);
            #[cfg(target_os = "linux")]
            assert!(panel.frames.lock().unwrap().is_some());
            assert_eq!(panel.viewer.borrow().as_ref().unwrap().deliver("Page.screencastFrame", &chromium["frame"]), None);
        });
        let Ok(TextEvent::Text(frame)) = server.receive(&second_events) else { panic!("esperava quadro após saída tardia") };
        let frame: serde_json::Value = serde_json::from_str(&frame).unwrap();
        assert!(frame == json!({"method": "Page.screencastFrame", "params": chromium["frame"]}), "o quadro congelado continua no novo espectador");
        panel.read_with(cx, |panel, _| panel.end_viewer());
        let Ok(TextEvent::Text(detached)) = server.receive(&second_events) else { panic!("esperava encerramento") };
        assert_eq!(serde_json::from_str::<serde_json::Value>(&detached).unwrap(), json!({"method": "Inspector.detached", "params": {"reason": "target_closed"}}));
        assert!(matches!(server.receive(&second_events), Ok(TextEvent::Closed)));
        let Request::Unwatch { id, .. } = server.receive(&server.requests) else { panic!("esperava saída do atual") };
        assert_eq!(id, second_id);
        panel.read_with(cx, |panel, _| {
            panel.unwatch(id);
            assert!(panel.viewer.borrow().is_none());
            #[cfg(target_os = "linux")]
            assert!(panel.frames.lock().unwrap().is_none());
        });
    }

    #[gpui::test]
    fn producer_refuses_watch_while_the_engine_is_starting(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let (viewer, received) = relay::Viewer::pair(1);
        let (reply, mut response) = futures::channel::oneshot::channel();
        panel.update(cx, |panel, cx| panel.watch(viewer, reply, cx));
        assert_eq!(response.try_recv().unwrap(), Some(Err("erro: o navegador da sessao proof::native ainda esta iniciando, tente de novo em instantes".into())));
        assert!(received.is_closed());
        assert!(panel.read_with(cx, |panel, _| panel.viewer.borrow().is_none()));
    }

    #[cfg(target_os = "linux")]
    struct CdpPipeProbe {
        messages: std::sync::mpsc::Receiver<serde_json::Value>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        reader: Option<std::thread::JoinHandle<Result<(), String>>>,
    }

    #[cfg(target_os = "linux")]
    impl CdpPipeProbe {
        fn new(mut pipe: std::io::PipeReader) -> Self {
            use std::{io::Read, os::fd::AsRawFd, sync::{Arc, atomic::{AtomicBool, Ordering}}};
            // O leitor precisa terminar com prazo mesmo se uma asserção falhar antes de soltar os escritores.
            let flags = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL) };
            assert!(flags >= 0);
            assert_eq!(unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) }, 0);
            let (sent, messages) = std::sync::mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            let reader = std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                let mut pending = Vec::new();
                let mut chunk = [0; 4096];
                loop {
                    if stopped.load(Ordering::Relaxed) { return Err("leitor interrompido antes do EOF".into()); }
                    if std::time::Instant::now() >= deadline { return Err("pipe não chegou ao EOF no prazo".into()); }
                    match pipe.read(&mut chunk) {
                        Ok(0) => return if pending.is_empty() { Ok(()) } else { Err("JSON parcial antes do EOF".into()) },
                        Ok(n) => {
                            pending.extend_from_slice(&chunk[..n]);
                            while let Some(end) = pending.iter().position(|byte| *byte == 0) {
                                let value = serde_json::from_slice(&pending[..end]).map_err(|_| "JSON inválido no pipe")?;
                                pending.drain(..=end);
                                sent.send(value).map_err(|_| "observador do pipe encerrado")?;
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(2)),
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => return Err("falha ao ler pipe próprio".into()),
                    }
                }
            });
            Self { messages, stop, reader: Some(reader) }
        }

        fn next(&self) -> serde_json::Value {
            self.messages.recv_timeout(Duration::from_secs(2)).expect("o produtor precisa escrever no pipe CDP")
        }

        fn finish(mut self) {
            let deadline = std::time::Instant::now() + Duration::from_secs(6);
            while !self.reader.as_ref().unwrap().is_finished() {
                assert!(std::time::Instant::now() < deadline, "leitor CDP precisa terminar");
                std::thread::sleep(Duration::from_millis(2));
            }
            self.reader.take().unwrap().join().expect("thread do pipe falhou").expect("todos os escritores precisam ser soltos e produzir EOF");
            assert!(matches!(self.messages.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)), "nenhum comando CDP extra fica escondido após o EOF");
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for CdpPipeProbe {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(reader) = self.reader.take() {
                if reader.join().is_err() && !std::thread::panicking() { panic!("thread do pipe falhou ao encerrar"); }
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn producer_acks_the_displaced_frame_in_its_four_slot_queue_and_drops_cdp_at_shutdown(cx: &mut TestAppContext) {
        use crate::browser::cdp::Cdp;
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let (owner, owner_pipe) = Cdp::contract_peer("proof-owner-cdp");
        let owner_gone = Rc::downgrade(&owner);
        let owner_wire = CdpPipeProbe::new(owner_pipe);
        let (session, pipe) = Cdp::contract_peer("proof-viewer-cdp");
        let gone = Rc::downgrade(&session);
        let wire = CdpPipeProbe::new(pipe);
        panel.update(cx, |panel, _| {
            panel.cdp = Some(owner);
            *panel.relay.borrow_mut() = Some(session.clone());
            panel.listen_relay(&session, 1);
        });
        let (viewer, frames) = relay::Viewer::pair(701);
        let (reply, mut response) = futures::channel::oneshot::channel();
        panel.update(cx, |panel, cx| panel.watch(viewer, reply, cx));
        assert_eq!(response.try_recv().unwrap(), Some(Ok(())));
        let chromium: serde_json::Value = serde_json::from_str(include_str!("../../../backend/tests/fixtures/contract/remote-browser/chromium.json")).unwrap();
        for id in [41, 42, 43, 44, 45] {
            let mut frame = chromium["frame"].clone();
            frame["sessionId"] = id.into();
            session.contract_event("Page.screencastFrame", frame);
        }
        assert_eq!(wire.next(), json!({"id": 1, "sessionId": "proof-viewer-cdp", "method": "Page.screencastFrameAck", "params": {"sessionId": 41}}));
        for expected in [42, 43, 44, 45] {
            let relay::ViewerEvent::Cdp { text, frame } = frames.try_recv().unwrap() else { panic!("esperava quadro na fila do produtor") };
            assert_eq!(frame, Some(expected));
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(value["method"], "Page.screencastFrame");
            assert_eq!(value["params"]["sessionId"], expected);
            assert!(value["params"]["data"] == chromium["frame"]["data"]);
            assert_eq!(value["params"]["metadata"], chromium["frame"]["metadata"]);
        }
        assert!(frames.is_empty());
        drop(session);
        panel.update(cx, |panel, _| panel.drop_engine());
        assert!(gone.upgrade().is_none(), "o teste já soltou sua referência; o produtor deve soltar o CDP do espectador");
        assert!(owner_gone.upgrade().is_none(), "o produtor também deve soltar seu CDP principal");
        assert!(matches!(frames.try_recv(), Ok(relay::ViewerEvent::Detached("target_closed"))));
        assert!(frames.is_closed());
        assert_eq!(wire.next(), json!({"id": 2, "method": "Target.detachFromTarget", "params": {"sessionId": "proof-viewer-cdp"}}));
        assert_eq!(wire.next(), json!({"id": 3, "method": "Browser.close", "params": {}}));
        assert_eq!(owner_wire.next(), json!({"id": 1, "method": "Target.detachFromTarget", "params": {"sessionId": "proof-owner-cdp"}}));
        assert_eq!(owner_wire.next(), json!({"id": 2, "method": "Browser.close", "params": {}}));
        wire.finish();
        owner_wire.finish();
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn late_unwatch_keeps_the_live_cdp_and_current_unwatch_detaches_its_last_reference(cx: &mut TestAppContext) {
        use crate::browser::cdp::Cdp;
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let (owner, owner_pipe) = Cdp::contract_peer("proof-owner-cdp");
        let owner_wire = CdpPipeProbe::new(owner_pipe);
        let (session, pipe) = Cdp::contract_peer("proof-viewer-cdp");
        let gone = Rc::downgrade(&session);
        let wire = CdpPipeProbe::new(pipe);
        panel.update(cx, |panel, _| {
            panel.cdp = Some(owner);
            *panel.relay.borrow_mut() = Some(session.clone());
            panel.listen_relay(&session, 1);
        });
        let (old_viewer, old_frames) = relay::Viewer::pair(801);
        let (reply, mut response) = futures::channel::oneshot::channel();
        panel.update(cx, |panel, cx| panel.watch(old_viewer, reply, cx));
        assert_eq!(response.try_recv().unwrap(), Some(Ok(())));
        let (new_viewer, new_frames) = relay::Viewer::pair(802);
        let (reply, mut response) = futures::channel::oneshot::channel();
        panel.update(cx, |panel, cx| panel.watch(new_viewer, reply, cx));
        assert_eq!(response.try_recv().unwrap(), Some(Ok(())));
        assert!(matches!(old_frames.try_recv(), Ok(relay::ViewerEvent::Detached("replaced_by_another_viewer"))));
        assert!(old_frames.is_closed());
        drop(session);
        panel.read_with(cx, |panel, _| panel.unwatch(801));
        let chromium: serde_json::Value = serde_json::from_str(include_str!("../../../backend/tests/fixtures/contract/remote-browser/chromium.json")).unwrap();
        gone.upgrade().expect("saída antiga não pode soltar o novo CDP").contract_event("Page.screencastFrame", chromium["frame"].clone());
        let relay::ViewerEvent::Cdp { text, .. } = new_frames.try_recv().unwrap() else { panic!("esperava quadro depois do Unwatch antigo") };
        assert!(serde_json::from_str::<serde_json::Value>(&text).unwrap() == json!({"method": "Page.screencastFrame", "params": chromium["frame"]}));
        panel.read_with(cx, |panel, _| panel.unwatch(802));
        assert!(gone.upgrade().is_none(), "último Unwatch deve soltar a última referência do CDP do espectador");
        assert!(new_frames.is_closed());
        assert_eq!(wire.next(), json!({"id": 1, "method": "Target.detachFromTarget", "params": {"sessionId": "proof-viewer-cdp"}}));
        assert_eq!(wire.next(), json!({"id": 2, "method": "Browser.close", "params": {}}));
        wire.finish();
        panel.update(cx, |panel, _| panel.drop_engine());
        assert_eq!(owner_wire.next(), json!({"id": 1, "method": "Target.detachFromTarget", "params": {"sessionId": "proof-owner-cdp"}}));
        assert_eq!(owner_wire.next(), json!({"id": 2, "method": "Browser.close", "params": {}}));
        owner_wire.finish();
    }
}

impl EventEmitter<PanelEvent> for BrowserPanel {}

#[cfg(not(target_os = "macos"))]
type Ctl = Rc<crate::browser::control::Controller<crate::browser::control::CdpPage>>;

/// Janela que a página abriu com `window.opener` (login OAuth): ocupa o painel, e o agente age nela, até fechar.
#[cfg(target_os = "linux")]
struct Popup {
    engine: Rc<Engine>,
    /// Controlador, CDP e atividade da página de origem, devolvidos quando o popup fecha.
    opener: (Option<Ctl>, Option<Rc<crate::browser::cdp::Cdp>>, Option<Task<()>>),
    _drain: Task<()>,
}

/// Erros guardados para a lista do selo; a contagem segue além disso.
const ERRORS_KEPT: usize = 100;

/// Downloads lembrados por sessão, na lista e no verbo `downloads`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const DOWNLOADS_KEPT: usize = 50;

/// Campos de página de uma aba. A ativa vive nos campos do painel (o resto do código só conhece esses); a entrada dela
/// na faixa guarda o vazio, e trocar de aba é trocar o conteúdo dos dois lugares (`BrowserPanel::swap`).
struct PageTab {
    engine: Option<Result<Rc<Engine>, String>>,
    starting: Option<(String, By)>,
    _start: Option<Task<()>>,
    /// Canal de eventos do motor desta aba: cada evento já chega sabendo de que aba é.
    _drain: Option<Task<()>>,
    page: model::PageState,
    dismissed_notice: u32,
    page_errors: std::collections::VecDeque<String>,
    error_count: usize,
    errors_open: bool,
    #[cfg(not(target_os = "macos"))]
    controller: Option<Ctl>,
    #[cfg(not(target_os = "macos"))]
    cdp: Option<Rc<crate::browser::cdp::Cdp>>,
    #[cfg(not(target_os = "macos"))]
    _activity: Option<Task<()>>,
    #[cfg(not(target_os = "macos"))]
    login_hint: Option<String>,
    #[cfg(not(target_os = "macos"))]
    hint_checked: Option<String>,
    #[cfg(target_os = "linux")]
    popup: Option<Popup>,
    #[cfg(target_os = "linux")]
    engine_agent: bool,
    #[cfg(target_os = "linux")]
    emulated: Option<(f32, f32)>,
    #[cfg(target_os = "linux")]
    page_zoom: (f32, f32, f32),
    #[cfg(target_os = "linux")]
    cursor: CursorStyle,
    #[cfg(target_os = "linux")]
    last_fill: Option<String>,
    #[cfg(target_os = "linux")]
    scale: Rc<Cell<f32>>,
    /// Fica na entrada da faixa (não troca): conta os pedidos de dormir da aba escondida.
    #[cfg(not(target_os = "macos"))]
    idle: u64,
}

impl PageTab {
    fn blank() -> Self {
        Self { engine: None, starting: None, _start: None, _drain: None, page: model::PageState::default(), dismissed_notice: 0,
            page_errors: Default::default(), error_count: 0, errors_open: false,
            #[cfg(not(target_os = "macos"))] controller: None, #[cfg(not(target_os = "macos"))] cdp: None,
            #[cfg(not(target_os = "macos"))] _activity: None, #[cfg(not(target_os = "macos"))] login_hint: None,
            #[cfg(not(target_os = "macos"))] hint_checked: None, #[cfg(target_os = "linux")] popup: None,
            #[cfg(target_os = "linux")] engine_agent: false, #[cfg(target_os = "linux")] emulated: None,
            #[cfg(target_os = "linux")] page_zoom: (1., 0., 0.), #[cfg(target_os = "linux")] cursor: CursorStyle::Arrow,
            #[cfg(target_os = "linux")] last_fill: None, #[cfg(target_os = "linux")] scale: Rc::default(),
            #[cfg(not(target_os = "macos"))] idle: 0 }
    }

    /// A página principal da aba (não o popup dela).
    fn engine(&self) -> Option<Rc<Engine>> { self.engine.as_ref()?.as_ref().ok().cloned() }
}

/// O site (host sem `www.`) da página, só em http/https.
#[cfg(not(target_os = "macos"))]
fn site_of(page: &model::PageState) -> Option<String> {
    let url = url::Url::parse(page.url.as_deref()?).ok()?;
    if !matches!(url.scheme(), "http" | "https") { return None; }
    let host = url.host_str()?;
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

/// Um download da sessão, da aba que o pediu, com a hora (segundos desde 1970) em que começou.
#[cfg_attr(target_os = "macos", allow(dead_code))]
struct DownloadEntry {
    item: model::Download,
    tab: TabId,
    at: f64,
}

/// Passou do teto: saem os mais antigos já terminados até voltar a ele. Nunca um em andamento (o fim dele ficaria sem
/// linha), nem `keep`, o que acabou de entrar ou de mudar. Com todos baixando a lista passa do teto, e cada fim poda.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn trim_downloads(list: &mut Vec<DownloadEntry>, keep: &str) {
    while list.len() > DOWNLOADS_KEPT {
        let Some(at) = list.iter().position(|d| d.item.guid != keep && d.item.state != model::DownloadState::InProgress) else { return };
        list.remove(at);
    }
}

/// Nível e texto da linha que a console do agente recebe quando o download acaba agora; `before` é o estado anterior,
/// `None` se ele chegou já assim. O concluído leva o caminho, que só o app conhece.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn download_console_line(before: Option<&model::DownloadState>, item: &model::Download) -> Option<(&'static str, String)> {
    use model::DownloadState;
    if before.is_some_and(|s| *s != DownloadState::InProgress) { return None; }
    match &item.state {
        DownloadState::InProgress => None,
        DownloadState::Completed { path } =>
            Some(("download concluido", format!("{} ({})", path.display(), size_text(item.received.max(item.total.unwrap_or(0)))))),
        DownloadState::Failed { reason } => Some(("download falhou", format!("{}: {reason}", item.file))),
        DownloadState::Canceled => Some(("download cancelado", item.file.clone())),
    }
}

pub(super) struct BrowserPanel {
    /// `servidor::sessão` dona deste navegador: nome do sidecar que o hangar-preview lê.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    key: String,
    /// Abas da sessão. A ativa vive nos campos de página do painel; a entrada dela aqui guarda o vazio da troca.
    tabs: TabSet<Rc<RefCell<PageTab>>>,
    /// Aba escondida onde o agente agiu por último com `aba`: ganha a marca dele até virar a ativa.
    agent_mark: Option<TabId>,
    /// Janela do painel: os verbos de aba chegam sem ela e a pedem por aqui.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    window: gpui::AnyWindowHandle,
    /// Um só por painel: todas as abas nascem por ele, e é por ele que a página sabe se ainda cabe uma janela nova.
    #[cfg(not(target_os = "linux"))]
    starter: Option<Rc<dyn Fn(async_channel::Sender<crate::browser::Event>, DownloadSink) -> Result<Engine, String>>>,
    /// Vagas da faixa, contando as abas que a página pediu e que ainda nascem; acompanha cada mudança da faixa.
    room: TabRoom,
    /// Canal dos downloads de todas as abas, com o número de cada uma: não morre com o motor da aba que baixa.
    download_tx: async_channel::Sender<(TabId, model::Download)>,
    #[cfg(not(target_os = "macos"))]
    _downloads: Task<()>,
    /// A aba cuja página a tela remota mostra: os ouvintes do repasse das outras ficam quietos.
    #[cfg(not(target_os = "macos"))]
    relayed: Rc<Cell<TabId>>,
    /// Último `Page.startScreencast` pedido pelo celular: repetido na aba que entra.
    #[cfg(not(target_os = "macos"))]
    screencast: RefCell<Option<serde_json::Value>>,
    /// Downloads desta sessão, do mais antigo ao mais novo.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    downloads: Vec<DownloadEntry>,
    /// Download mostrado na linha abaixo da barra, a aba que o baixou e o endereço dela quando a linha apareceu.
    download_line: Option<(String, TabId, Option<String>)>,
    /// A lista "Downloads desta sessão" aberta abaixo da barra.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    downloads_open: bool,
    /// Download concluído desde a última vez que a lista foi aberta: o ponto verde do botão.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    downloads_unseen: bool,
    /// Página em que o dono marcou o antes ("Marcar antes"); nela o botão vira "Comparar", que fecha o par.
    visual_marked: Option<String>,
    /// Aba e hora (`EXTERNAL_EPOCH`) do último clique ou tecla da pessoa na página.
    #[cfg(target_os = "linux")]
    gesture: Option<(TabId, Duration)>,
    /// Falha do último "Marcar antes" ou "Comparar", na barra até o próximo clique.
    visual_note: Option<String>,
    /// Pedido de marcar em curso: o botão espera.
    visual_busy: bool,
    #[cfg(not(target_os = "macos"))]
    controller: Option<Rc<crate::browser::control::Controller<crate::browser::control::CdpPage>>>,
    /// CDP do motor, que o controlador usa.
    #[cfg(not(target_os = "macos"))]
    cdp: Option<Rc<crate::browser::cdp::Cdp>>,
    /// CDP do repasse da tela remota (`browser::relay`), que não passa pelo turno do controlador. No Windows é o do
    /// motor; no Linux é uma sessão própria no alvo, criada no primeiro espectador, com o screencast dele.
    #[cfg(not(target_os = "macos"))]
    relay: std::cell::RefCell<Option<Rc<crate::browser::cdp::Cdp>>>,
    /// Quem olha a tela remota; os ouvintes de evento do CDP guardam só referência fraca.
    #[cfg(not(target_os = "macos"))]
    viewer: Rc<std::cell::RefCell<Option<crate::browser::relay::Viewer>>>,
    /// Canal do espectador atual, para a thread do pipe entregar os quadros sem passar pela interface.
    #[cfg(target_os = "linux")]
    frames: std::sync::Arc<std::sync::Mutex<Option<async_channel::Sender<crate::browser::relay::ViewerEvent>>>>,
    /// Nasce na primeira navegação, que tem a janela.
    engine: Option<Result<Rc<Engine>, String>>,
    #[cfg(target_os = "linux")]
    popup: Option<Popup>,
    /// Endereço a abrir quando o motor terminar de nascer; `Some` enquanto ele nasce.
    starting: Option<(String, By)>,
    /// Sessão de outra máquina: a porta do SOCKS do servidor dela (`Hangar::session_proxy`), lida quando o motor nasce.
    #[cfg(target_os = "linux")]
    pub(super) proxy: Option<Result<u16, String>>,
    /// O do contexto onde o agente remoto navega (`Hangar::agent_proxy`), longe dos cookies e da rede da pessoa.
    #[cfg(target_os = "linux")]
    pub(super) agent_proxy: Option<Result<u16, String>>,
    /// O motor de agora nasceu no contexto do agente.
    #[cfg(target_os = "linux")]
    engine_agent: bool,
    /// O proxy já foi relido para este nascimento: em erro de novo, o motor nasce com o erro, sem pedir outra vez.
    #[cfg(target_os = "linux")]
    proxy_reread: bool,
    _start: Option<Task<()>>,
    address: Entity<InputState>,
    /// Resposta do `prompt` da página, na caixa do diálogo.
    dialog_input: Entity<InputState>,
    page: model::PageState,
    /// Endereço recusado, mostrado embaixo da barra.
    invalid: Option<String>,
    /// Status da importação do login do Chrome, mostrado embaixo da barra.
    #[cfg(not(target_os = "macos"))]
    cookies_status: Option<String>,
    /// Login pedido com o motor ainda nascendo: a importação segue quando o CDP dele existir.
    #[cfg(not(target_os = "macos"))]
    import_pending: bool,
    /// A aba que pediu a importação pendente: ela segue quando essa aba nascer, mesmo escondida. `None` = a ativa.
    #[cfg(not(target_os = "macos"))]
    import_tab: Option<TabId>,
    /// Sobe a cada leitura de cookies iniciada: o resultado de uma leitura substituída não responde ao pedido novo.
    #[cfg(not(target_os = "macos"))]
    import_seq: u64,
    /// Cookies sendo buscados (disco ou depuração) até `apply_cookies`: a linha de status não pode sumir no meio.
    #[cfg(not(target_os = "macos"))]
    importing: bool,
    /// Site escolhido no diálogo: só os cookies dele e dos domínios-pai entram. `None` = todos os sites.
    #[cfg(not(target_os = "macos"))]
    import_site: Option<String>,
    /// Site cuja página mostrou campo de senha: a linha que sugere trazer o login. Nunca importa sozinha.
    #[cfg(not(target_os = "macos"))]
    login_hint: Option<String>,
    /// Último site conferido atrás de campo de senha, para não repetir a cada evento da mesma página.
    #[cfg(not(target_os = "macos"))]
    hint_checked: Option<String>,
    /// Pedido do agente (`hangar-preview login`) esperando a pessoa: site (`None` = todos) e quem responde.
    #[cfg(not(target_os = "macos"))]
    login_request: Option<(Option<String>, futures::channel::oneshot::Sender<crate::browser::control::Reply>)>,
    /// Pedido do agente já aprovado: recebe só a contagem ou o motivo quando a importação termina.
    #[cfg(not(target_os = "macos"))]
    login_reply: Option<(Option<String>, futures::channel::oneshot::Sender<crate::browser::control::Reply>)>,
    /// Perfis com cookies em disco esperando a pessoa escolher de qual trazer.
    #[cfg(target_os = "linux")]
    cookie_sources: Vec<crate::browser::chrome_import::disk::Source>,
    /// URL cujo login já foi preenchido com as senhas salvas do Chrome, para não repetir a cada evento da mesma página.
    #[cfg(target_os = "linux")]
    last_fill: Option<String>,
    focus: FocusHandle,
    /// Origem da página no último desenho: o ponteiro chega ao motor relativo a ela.
    origin: Rc<Cell<Point<Pixels>>>,
    /// Tela emulada pelo `layout` do agente (largura, altura em px da página): desenhada encaixada, sem esticar.
    #[cfg(target_os = "linux")]
    emulated: Option<(f32, f32)>,
    /// px da página por px do painel na tela emulada; 1 sem emulação.
    page_scale: Rc<Cell<f32>>,
    /// Área visível da página na tela emulada (`visualViewport`: zoom e deslocamento). Página sem `viewport` de celular
    /// abre afastada, e o `Input` do CDP conta em px do layout. Relida a cada pergunta do cursor.
    #[cfg(target_os = "linux")]
    page_zoom: (f32, f32, f32),
    /// Decidido pelo `Hangar` a cada quadro (`browser_visible`).
    shown: bool,
    /// O painel está hospedado numa janela secundária destacada.
    detached: bool,
    /// Último quadro da página, mostrado no lugar dela enquanto um diálogo ou aviso a cobre (Windows: a página nativa
    /// fica por cima de tudo e precisa sair da frente).
    #[cfg(target_os = "windows")]
    still: Option<Arc<Image>>,
    /// Quadros que saíram da tela: o `Hangar` os tira do cache e do atlas da GPU, que não os soltam sozinhos.
    #[cfg(target_os = "windows")]
    released: Vec<Arc<Image>>,
    /// Sobe a cada vez que o painel é coberto: captura de uma cobertura anterior que chega atrasada é descartada.
    #[cfg(target_os = "windows")]
    cover_gen: u32,
    /// Aviso do próprio painel (preenchimento do login que falhou), ao lado do `notice` que vem da página.
    local_notice: Option<String>,
    /// Cursor da página sob o mouse: o Chromium sem janela não avisa quando ele muda, então a página é perguntada.
    #[cfg(target_os = "linux")]
    cursor: CursorStyle,
    /// Pergunta do cursor em andamento e o último ponto pedido: uma pergunta por vez, sempre do ponto mais novo.
    #[cfg(target_os = "linux")]
    cursor_probe: (bool, Option<Point<Pixels>>),
    /// Erros da página desde a última navegação (JS não tratado, `console.error`, recurso que falhou), para o selo.
    page_errors: std::collections::VecDeque<String>,
    error_count: usize,
    errors_open: bool,
    /// O print da página está sendo tirado: o botão fica ocupado.
    shooting: bool,
    /// Modo "Escolher elemento".
    #[cfg(not(target_os = "macos"))]
    pick: pick::Picking,
    /// O endereço acabou de ir para a área de transferência: o ícone vira um visto por um instante.
    copied: bool,
    /// Aviso que a pessoa fechou no ×: o motor reenvia o estado inteiro, e o aviso voltaria a cada evento.
    dismissed_notice: u32,
    /// O agente navegou com a pessoa digitando no endereço: ao sair do campo, a barra volta ao endereço da página.
    address_stale: bool,
    /// O que o agente está fazendo, enquanto a faixa aparece.
    #[cfg(not(target_os = "macos"))]
    agent: Option<String>,
    /// Verbos do agente em andamento; a faixa só começa a sumir com zero.
    #[cfg(not(target_os = "macos"))]
    agent_running: u32,
    /// Muda a cada ação: o sumiço agendado por uma ação velha não apaga a faixa de uma nova.
    #[cfg(not(target_os = "macos"))]
    agent_seq: u64,
    #[cfg(not(target_os = "macos"))]
    paused: Option<Pause>,
    /// A sessão dona deste navegador está trabalhando: a faixa fica entre uma ação e outra, sem subir e descer.
    #[cfg(not(target_os = "macos"))]
    pub(super) session_working: bool,
    /// Fim do último verbo: aviso de entrada da página que chega logo depois é eco da entrada sintética do agente.
    #[cfg(target_os = "windows")]
    agent_finished_at: Option<std::time::Instant>,
    #[cfg(not(target_os = "macos"))]
    _activity: Option<Task<()>>,
    /// Clientes CDP externos conectados em `/cdp/browser`: enquanto houver algum, a aba oculta não dorme.
    #[cfg(target_os = "linux")]
    cdp_clients: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Conta os pedidos de dormir: só o último, sem uso desde então, descansa a página escondida.
    #[cfg(not(target_os = "macos"))]
    idle: Cell<u64>,
    /// Último estado do sidecar a gravar: chave, `(aba, endereço, título)` de cada aba e a ativa.
    #[cfg(not(target_os = "macos"))]
    sidecar: std::sync::Arc<std::sync::Mutex<Option<(String, Vec<(TabId, String, String)>, TabId)>>>,
    /// Escala da janela já passada ao controlador; 0 = nenhuma ainda.
    #[cfg(target_os = "linux")]
    scale: Rc<Cell<f32>>,
    _drain: Option<Task<()>>,
    _subscriptions: [Subscription; 5],
}

/// Executa `f` no `BrowserPanel` usando a janela atualmente vinculada em `panel.window`, acompanhando
/// destaque e encaixe. Devolve `false` apenas quando o próprio `BrowserPanel` foi solto; erro transitório
/// de janela em fechamento não encerra o laço de `drain`.
fn update_in_current_window(
    this: &WeakEntity<BrowserPanel>,
    cx: &mut AsyncApp,
    f: impl FnOnce(&mut BrowserPanel, &mut Window, &mut Context<BrowserPanel>),
) -> bool {
    let Ok(handle) = this.read_with(cx, |panel, _| panel.window) else { return false };
    let _ = handle.update(cx, |_, window, cx| {
        let _ = this.update(cx, |panel, cx| f(panel, window, cx));
    });
    true
}

/// Executa `f` no `BrowserPanel` usando a janela que atualmente o hospeda (principal ou destacada).
pub(super) fn update_browser_in_window(
    browser: &Entity<BrowserPanel>,
    main_window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut BrowserPanel, &mut Window, &mut Context<BrowserPanel>),
) {
    let mut f = Some(f);
    let target = browser.read(cx).window;
    if target != main_window.window_handle()
        && target.update(cx, |_, popout_window, cx| {
            if let Some(f) = f.take() {
                browser.update(cx, |panel, cx| f(panel, popout_window, cx));
            }
        }).is_ok()
    {
        return;
    }
    if let Some(f) = f.take() {
        browser.update(cx, |panel, cx| f(panel, main_window, cx));
    }
}

impl BrowserPanel {
    fn new(key: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder(tr("browser_address")));
        let dialog_input = cx.new(|cx| InputState::new(window, cx));
        let focus = cx.focus_handle();
        // A primeira aba existe desde já, ainda sem página: o painel nunca fica sem aba ativa enquanto vive.
        let mut tabs = TabSet::default();
        let _ = tabs.open(Rc::new(RefCell::new(PageTab::blank())));
        let room = TabRoom::default();
        room.set_open(tabs.list().count());
        #[cfg_attr(target_os = "macos", allow(unused_variables))]
        let (download_tx, downloads) = async_channel::unbounded::<(TabId, model::Download)>();
        #[cfg(not(target_os = "macos"))]
        let downloads = cx.spawn_in(window, async move |this, cx| {
            while let Ok((tab, item)) = downloads.recv().await {
                if this.update_in(cx, |this, _, cx| this.download_event(tab, item, cx)).is_err() { break; }
            }
        });
        let subscriptions = Self::wire_window_subscriptions(&address, &focus, window, cx);
        Self { key, tabs, agent_mark: None, window: window.window_handle(), #[cfg(not(target_os = "linux"))] starter: None, room, download_tx,
            #[cfg(not(target_os = "macos"))] _downloads: downloads,
            #[cfg(not(target_os = "macos"))] relayed: Rc::new(Cell::new(1)), #[cfg(not(target_os = "macos"))] screencast: RefCell::default(),
            downloads: Vec::new(), download_line: None, downloads_open: false, downloads_unseen: false,
            visual_marked: None, visual_note: None, visual_busy: false,
            #[cfg(target_os = "linux")]
            gesture: None,
            #[cfg(not(target_os = "macos"))] controller: None, #[cfg(not(target_os = "macos"))] cdp: None,
            #[cfg(not(target_os = "macos"))] relay: Default::default(), #[cfg(not(target_os = "macos"))] viewer: Rc::default(), #[cfg(target_os = "linux")] frames: Default::default(), #[cfg(not(target_os = "macos"))] import_pending: false, #[cfg(not(target_os = "macos"))] import_tab: None, #[cfg(not(target_os = "macos"))] import_seq: 0, #[cfg(not(target_os = "macos"))] importing: false, #[cfg(not(target_os = "macos"))] import_site: None, #[cfg(not(target_os = "macos"))] login_hint: None, #[cfg(not(target_os = "macos"))] hint_checked: None, #[cfg(not(target_os = "macos"))] login_request: None, #[cfg(not(target_os = "macos"))] login_reply: None, #[cfg(target_os = "linux")] cookie_sources: Vec::new(), engine: None, #[cfg(target_os = "linux")] popup: None, starting: None, #[cfg(target_os = "linux")] proxy: None, #[cfg(target_os = "linux")] agent_proxy: None, #[cfg(target_os = "linux")] engine_agent: false, #[cfg(target_os = "linux")] proxy_reread: false, _start: None, address, dialog_input, page: model::PageState::default(), invalid: None, #[cfg(not(target_os = "macos"))] cookies_status: None, #[cfg(target_os = "linux")] last_fill: None, focus,
            origin: Rc::default(), #[cfg(target_os = "linux")] emulated: None, page_scale: Rc::new(Cell::new(1.)), #[cfg(target_os = "windows")] still: None, #[cfg(target_os = "windows")] released: Vec::new(), #[cfg(target_os = "windows")] cover_gen: 0, #[cfg(target_os = "linux")] page_zoom: (1., 0., 0.), shown: false, detached: false, local_notice: None, #[cfg(target_os = "linux")] cursor: CursorStyle::Arrow, #[cfg(target_os = "linux")] cursor_probe: (false, None), page_errors: Default::default(), error_count: 0, errors_open: false, shooting: false, #[cfg(not(target_os = "macos"))] pick: Default::default(), copied: false, dismissed_notice: 0, address_stale: false, #[cfg(not(target_os = "macos"))] agent: None, #[cfg(not(target_os = "macos"))] agent_running: 0,
            #[cfg(not(target_os = "macos"))] agent_seq: 0, #[cfg(not(target_os = "macos"))] paused: None, #[cfg(not(target_os = "macos"))] session_working: false, #[cfg(target_os = "windows")] agent_finished_at: None, #[cfg(not(target_os = "macos"))] _activity: None, #[cfg(target_os = "linux")] cdp_clients: Default::default(), #[cfg(not(target_os = "macos"))] idle: Cell::new(0), #[cfg(not(target_os = "macos"))] sidecar: Default::default(), #[cfg(target_os = "linux")] scale: Rc::default(), _drain: None, _subscriptions: subscriptions }
    }

    /// Registra os observadores do campo de endereço e de foco na `window`. Como o `sync_browser` pode atualizar a
    /// entidade a partir da janela principal enquanto o painel está destacado, `PressEnter` e `on_blur` reencaminham
    /// via `cx.defer` para `this.window` quando o callback chegar com outra janela.
    fn wire_window_subscriptions(
        address: &Entity<InputState>,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 5] {
        let address_focus = address.focus_handle(cx);
        [
            cx.subscribe_in(address, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let target = this.window;
                    if target == window.window_handle() {
                        this.submit(window, cx);
                    } else {
                        let entity = cx.weak_entity();
                        cx.defer(move |cx| {
                            let _ = target.update(cx, |_, actual_window, cx| {
                                let _ = entity.update(cx, |this, cx| this.submit(actual_window, cx));
                            });
                        });
                    }
                }
            }),
            cx.on_focus(&address_focus, window, |this, _, _| if let Some(engine) = this.engine() { engine.release_focus() }),
            cx.on_blur(&address_focus, window, |this, window, cx| if std::mem::take(&mut this.address_stale) {
                let target = this.window;
                if target == window.window_handle() {
                    let url = this.page.url.clone().unwrap_or_default();
                    this.address.update(cx, |input, cx| input.set_value(url, window, cx));
                } else {
                    let entity = cx.weak_entity();
                    cx.defer(move |cx| {
                        let _ = target.update(cx, |_, actual_window, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                let url = this.page.url.clone().unwrap_or_default();
                                this.address.update(cx, |input, cx| input.set_value(url, actual_window, cx));
                            });
                        });
                    });
                }
            }),
            cx.on_focus(focus, window, |this, _, _| if let Some(engine) = this.engine() { engine.focus(true) }),
            cx.on_blur(focus, window, |this, _, _| if let Some(engine) = this.engine() { engine.focus(false) }),
        ]
    }

    fn maybe_anchor(&self, el: Div, id: &'static str) -> Div {
        if self.detached { el } else { popup::anchor(el, id) }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn set_detached(&mut self, detached: bool, cx: &mut Context<Self>) {
        if self.detached == detached { return; }
        self.detached = detached;
        cx.notify();
    }

    /// Revincula campo de endereço, diálogo e observadores de foco quando o painel muda entre a janela principal
    /// e a janela destacada.
    #[cfg(target_os = "linux")]
    pub(super) fn bind_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let addr_value = self.address.read(cx).value().to_string();
        let dialog_value = self.dialog_input.read(cx).value().to_string();
        let address = cx.new(|cx| InputState::new(window, cx).placeholder(tr("browser_address")));
        if !addr_value.is_empty() {
            address.update(cx, |input, cx| input.set_value(addr_value, window, cx));
        }
        let dialog_input = cx.new(|cx| InputState::new(window, cx));
        if !dialog_value.is_empty() {
            dialog_input.update(cx, |input, cx| input.set_value(dialog_value, window, cx));
        }
        let focus = self.focus.clone();
        self._subscriptions = Self::wire_window_subscriptions(&address, &focus, window, cx);
        self.address = address;
        self.dialog_input = dialog_input;
        self.window = window.window_handle();
        self.scale.set(0.);
        cx.notify();
    }

    /// A aba na tela; 0 só depois de a última fechar.
    fn active_id(&self) -> TabId { self.tabs.active().unwrap_or(0) }

    /// A faixa ganhou ou perdeu aba: as vagas que a página consulta acompanham.
    fn tabs_changed(&self) { self.room.set_open(self.tabs.list().count()); }

    /// Para onde vão os downloads da aba cujo número está em `tab`.
    fn download_sink(&self, tab: Rc<Cell<TabId>>) -> DownloadSink { DownloadSink::new(tab, self.download_tx.clone()) }

    /// Troca os campos de página do painel pelos guardados em `t`: a mesma troca leva e traz.
    fn swap(&mut self, t: &mut PageTab) {
        use std::mem::swap;
        swap(&mut self.engine, &mut t.engine);
        swap(&mut self.starting, &mut t.starting);
        swap(&mut self._start, &mut t._start);
        swap(&mut self._drain, &mut t._drain);
        swap(&mut self.page, &mut t.page);
        swap(&mut self.dismissed_notice, &mut t.dismissed_notice);
        swap(&mut self.page_errors, &mut t.page_errors);
        swap(&mut self.error_count, &mut t.error_count);
        swap(&mut self.errors_open, &mut t.errors_open);
        #[cfg(not(target_os = "macos"))]
        {
            swap(&mut self.controller, &mut t.controller);
            swap(&mut self.cdp, &mut t.cdp);
            swap(&mut self._activity, &mut t._activity);
            swap(&mut self.login_hint, &mut t.login_hint);
            swap(&mut self.hint_checked, &mut t.hint_checked);
        }
        #[cfg(target_os = "linux")]
        {
            swap(&mut self.popup, &mut t.popup);
            swap(&mut self.engine_agent, &mut t.engine_agent);
            swap(&mut self.emulated, &mut t.emulated);
            swap(&mut self.page_zoom, &mut t.page_zoom);
            swap(&mut self.cursor, &mut t.cursor);
            swap(&mut self.last_fill, &mut t.last_fill);
            swap(&mut self.scale, &mut t.scale);
        }
    }

    /// Roda `f` com a aba `id` nos campos do painel; o `bool` diz se ela é a ativa. Aba escondida volta ao lugar no fim.
    /// `f` não abre, troca nem fecha aba, e não grava o sidecar: durante ela a faixa está com a ativa fora do lugar.
    fn in_tab<R>(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) -> R) -> Option<R> {
        if self.tabs.active() == Some(id) { return Some(f(self, true, window, cx)); }
        let slot = self.tabs.get(id)?.clone();
        self.swap(&mut slot.borrow_mut());
        let out = f(self, false, window, cx);
        self.swap(&mut slot.borrow_mut());
        Some(out)
    }

    /// Entrega os eventos de um motor ao painel, com a aba dele. `slot` diz a aba: a que ainda vai entrar na faixa só
    /// recebe o número depois. Sempre consulta `self.window` para acompanhar o painel entre a janela principal e a destacada.
    fn drain(slot: Rc<Cell<TabId>>, received: async_channel::Receiver<crate::browser::Event>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Ok(event) = received.recv().await {
                if !update_in_current_window(&this, cx, |this, window, cx| this.receive(slot.get(), event, window, cx)) {
                    break;
                }
            }
        })
    }

    /// A página principal da aba `id`, ativa ou escondida.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn tab_engine(&self, id: TabId) -> Option<Rc<Engine>> {
        if self.tabs.active() == Some(id) { return self.engine.as_ref()?.as_ref().ok().cloned(); }
        self.tabs.get(id)?.borrow().engine()
    }

    /// O controlador da aba `id`, ativa ou escondida.
    #[cfg(not(target_os = "macos"))]
    fn tab_controller(&self, id: TabId) -> Option<Ctl> {
        if self.tabs.active() == Some(id) { return self.controller.clone(); }
        self.tabs.get(id)?.borrow().controller.clone()
    }

    /// A página da ativa na frente da janela dela no Chromium: a que abriu um link `_blank` divide a janela com a aba que
    /// ele abriu, e a de trás não compõe quadro (painel sem screencast, `shot` parado).
    #[cfg(target_os = "linux")]
    fn front_active(&self) {
        if let Some(Ok(engine)) = &self.engine { engine.bring_to_front(); }
    }

    /// `(aba, endereço, título)` de cada aba, na ordem da faixa; a ativa pelos campos do painel.
    fn tab_rows(&self) -> Vec<(TabId, String, String)> {
        let active = self.tabs.active();
        self.tabs.list().map(|(id, slot)| {
            if Some(id) == active { return (id, self.page.url.clone().unwrap_or_default(), self.page.title.clone()); }
            let t = slot.borrow();
            (id, t.page.url.clone().unwrap_or_default(), t.page.title.clone())
        }).collect()
    }

    /// A ativa sai da tela: a página se esconde, o controlador passa ao viewport fixo, e os campos dela voltam à entrada
    /// da faixa. O painel fica com o vazio até outra entrar.
    fn stow_active(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tabs.active() else { return };
        #[cfg(not(target_os = "macos"))]
        self.stop_pick(cx);
        if let Some(engine) = self.engine() { engine.hide(); }
        #[cfg(not(target_os = "macos"))]
        if let Some(ctl) = self.controller.clone() { cx.spawn(async move |_, _| ctl.set_hidden(true).await).detach(); }
        #[cfg(target_os = "windows")]
        {
            self.cover_gen += 1;
            if let Some(old) = self.still.take() { self.released.push(old); }
        }
        #[cfg(target_os = "linux")]
        { self.cursor_probe = (false, None); }
        (self.local_notice, self.invalid) = (None, None);
        if let Some(slot) = self.tabs.get(id).cloned() { self.swap(&mut slot.borrow_mut()); }
        #[cfg(not(target_os = "macos"))]
        self.schedule_tab_sleep(id, cx);
        #[cfg(target_os = "macos")]
        let _ = cx;
    }

    /// A aba `id` acabou de entrar nos campos do painel: barra, controlador, tela remota e sidecar passam a ela.
    fn show_active(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_mark == Some(id) { self.agent_mark = None; }
        let url = self.page.url.clone().unwrap_or_default();
        self.address.update(cx, |input, cx| input.set_value(url, window, cx));
        self.address_stale = false;
        // O campo do `prompt` é um só no painel: a aba que entra traz o texto sugerido do diálogo dela, nunca o que foi
        // digitado na outra.
        let prompt = self.page.dialog.as_ref().filter(|d| d.kind == "prompt").map(|d| d.default.clone()).unwrap_or_default();
        self.dialog_input.update(cx, |input, cx| input.set_value(prompt, window, cx));
        #[cfg(not(target_os = "macos"))]
        if let Some(ctl) = self.controller.clone() {
            let hidden = !self.shown;
            cx.spawn(async move |_, _| ctl.set_hidden(hidden).await).detach();
        }
        #[cfg(target_os = "linux")]
        {
            if let Some(engine) = self.engine() { drop(engine.wake()); }
            self.front_active();
            self.schedule_sleep(cx);
        }
        #[cfg(target_os = "windows")]
        if let Some(engine) = self.engine() {
            engine.wake();
            let history = engine.history();
            cx.spawn(async move |_, _| history.await).detach();
            self.schedule_sleep(cx);
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.move_viewer(id, cx);
            self.save_sidecar(cx);
        }
        cx.notify();
    }

    /// Aba nova no fim da faixa, já ativa; com `url`, a página abre nela. Cheia: `Err`, e nada muda.
    pub(super) fn open_tab(&mut self, url: Option<String>, by: By, window: &mut Window, cx: &mut Context<Self>) -> Result<TabId, ()> {
        // Conta as abas que a página pediu e que ainda nascem: a vaga delas já está tomada.
        if self.room.full() || self.tabs.list().count() >= MAX_TABS { return Err(()); }
        self.stow_active(cx);
        // O painel já está com o vazio que a troca devolveu: é a aba nova.
        let id = self.tabs.open(Rc::new(RefCell::new(PageTab::blank()))).map_err(|_| ())?;
        self.tabs_changed();
        self.show_active(id, window, cx);
        if let Some(url) = url { self.go(url, by, window, cx); }
        Ok(id)
    }

    /// Diz se a aba existe. A ativa não muda nada.
    pub(super) fn switch_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.tabs.active() == Some(id) { return true; }
        if self.tabs.get(id).is_none() { return false; }
        self.stow_active(cx);
        let _ = self.tabs.switch(id);
        if let Some(slot) = self.tabs.get(id).cloned() { self.swap(&mut slot.borrow_mut()); }
        self.show_active(id, window, cx);
        true
    }

    /// Diz se a aba existia. Fechar a ativa leva à anterior a ela (`TabSet::close`); fechar a última fecha o navegador.
    pub(super) fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_active = self.tabs.active() == Some(id);
        if was_active {
            #[cfg(not(target_os = "macos"))]
            self.stop_pick(cx);
            if let Some(engine) = self.engine() { engine.hide(); }
        }
        let Ok(closed) = self.tabs.close(id) else { return false };
        self.tabs_changed();
        // A aba que esperava o motor para importar o login saiu: o pedido acaba aqui, não fica preso.
        #[cfg(not(target_os = "macos"))]
        if self.import_tab == Some(id) && std::mem::take(&mut self.import_pending) {
            self.import_tab = None;
            self.finish_login(Err("a aba que pediu o login fechou antes de o navegador subir".into()));
            self.cookies_status = None;
        }
        // A ativa leva embora os campos do painel; o vazio dela fica no painel até a próxima entrar.
        if was_active { self.swap(&mut closed.tab.borrow_mut()); }
        // Motor solto: o alvo (Linux) ou a WebView (Windows) da aba fecha. Verbo em voo segura só o controlador.
        drop(closed);
        if self.agent_mark == Some(id) { self.agent_mark = None; }
        match self.tabs.active() {
            Some(next) if was_active => {
                if let Some(slot) = self.tabs.get(next).cloned() { self.swap(&mut slot.borrow_mut()); }
                self.show_active(next, window, cx);
            }
            Some(_) => {
                #[cfg(not(target_os = "macos"))]
                self.save_sidecar(cx);
                cx.notify();
            }
            None => {
                #[cfg(not(target_os = "macos"))]
                self.end_viewer();
                cx.emit(PanelEvent::Close { key: self.key.clone() });
            }
        }
        true
    }

    fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.active() { self.close_tab(id, window, cx); }
    }

    /// Ctrl+T e o `+`: aba vazia com o endereço em foco.
    fn new_tab_by_person(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.open_tab(None, By::User, window, cx) {
            Ok(_) => self.focus_address(window, cx),
            Err(()) => { self.local_notice = Some(tr("browser_tabs_full")); cx.notify(); }
        }
    }

    /// Ctrl+Tab e Ctrl+Shift+Tab, em roda.
    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<TabId> = self.tabs.list().map(|(id, _)| id).collect();
        let Some(at) = ids.iter().position(|id| Some(*id) == self.tabs.active()) else { return };
        let next = if forward { (at + 1) % ids.len() } else { (at + ids.len() - 1) % ids.len() };
        self.switch_tab(ids[next], window, cx);
    }

    fn tab_key(&mut self, key: crate::browser::TabKey, window: &mut Window, cx: &mut Context<Self>) {
        use crate::browser::TabKey;
        match key {
            TabKey::New => self.new_tab_by_person(window, cx),
            TabKey::Close => self.close_active_tab(window, cx),
            TabKey::Next => self.cycle_tab(true, window, cx),
            TabKey::Previous => self.cycle_tab(false, window, cx),
        }
    }

    /// Página nova pedida pela página da aba `from` (link `_blank`, `window.open` sem janela de popup): entra no fim
    /// da faixa e vira a ativa. Sem lugar, o endereço abre na aba que pediu. A vaga é reservada antes de a página nascer
    /// (no Windows, pelo `Starter`, que decide antes do motor existir).
    #[cfg(not(target_os = "macos"))]
    #[cfg_attr(target_os = "linux", allow(unused_variables))]
    fn page_opened_tab(&mut self, from: TabId, new: crate::browser::NewTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(opener) = self.tab_engine(from) else {
            // A aba que pediu já fechou: ninguém vai adotar a página nova. No Linux o alvo fecha aqui; no Windows a WebView
            // dela mora na fila do motor que fechou e sai com ele.
            crate::log_line(&format!("[nav] aba {from} fechou antes da pagina que ela abriu: descartada"));
            #[cfg(target_os = "linux")]
            Engine::close_orphan(&new.target);
            return;
        };
        #[cfg(target_os = "linux")]
        {
            let Some(reservation) = self.room.reserve() else {
                opener.open_here(&new.target);
                self.local_notice = Some(tr("browser_tabs_full_here"));
                return cx.notify();
            };
            let agent = if self.tabs.active() == Some(from) { self.engine_agent } else { self.tabs.get(from).is_some_and(|t| t.borrow().engine_agent) };
            let (events, received) = async_channel::unbounded();
            // O número da aba nova só existe quando ela entra na faixa; os downloads dela já usam a célula.
            let slot = Rc::new(Cell::new(0));
            let adopting = opener.adopt_tab(new.target.clone(), events, self.download_sink(slot.clone()));
            let (target, opener) = (new.target, Rc::downgrade(&opener));
            cx.spawn(async move |this, cx| {
                let adopted = adopting.await;
                let _ = update_in_current_window(&this, cx, |this, window, cx| {
                    match adopted {
                        Ok(engine) => if let Err(engine) = this.adopt_tab(Rc::new(engine), received, slot, agent, None, window, cx) {
                            // Antes de o motor adotado sair, que fecha o alvo: o `open_here` ainda lê o endereço dele.
                            if let Some(opener) = opener.upgrade() { opener.open_here(&target); }
                            drop(engine);
                            this.local_notice = Some(tr("browser_tabs_full_here"));
                            cx.notify();
                        },
                        // A página fechou antes de ser adotada (o link era um download): não é falha.
                        Err(e) if e.starts_with(crate::browser::POPUP_GONE) => {}
                        Err(e) => {
                            eprintln!("[nav] aba nova da pagina nao abriu: {e}");
                            this.local_notice = Some(tr("browser_tab_failed").replace("{e}", &e));
                            cx.notify();
                        }
                    }
                    // A aba já entrou na faixa (ou não nasceu): a vaga reservada sai.
                    drop(reservation);
                });
            }).detach();
        }
        #[cfg(target_os = "windows")]
        match opener.take_tab_request() {
            Some(crate::browser::TabRequest::Opened { engine, events, tab, reservation }) => {
                if let Err(engine) = self.adopt_tab(Rc::new(engine), events, tab, false, Some(new.url.clone()), window, cx) {
                    drop(engine);
                    if !matches!(new.url.as_str(), "" | "about:blank") { opener.load(&new.url); }
                    self.local_notice = Some(tr("browser_tabs_full_here"));
                    cx.notify();
                }
                drop(reservation);
            }
            Some(crate::browser::TabRequest::Full) => { self.local_notice = Some(tr("browser_tabs_full_here")); cx.notify(); }
            Some(crate::browser::TabRequest::Failed(e)) => { self.local_notice = Some(tr("browser_tab_failed").replace("{e}", &e)); cx.notify(); }
            None => {}
        }
    }

    /// A aba que a página abriu, com motor e canal já prontos, entra no fim da faixa como a ativa; `slot` recebe o
    /// número dela. `agent` (Linux): o motor é do contexto do agente remoto, como o da aba que a abriu. `url` (Windows):
    /// o endereço pedido, até a página mandar o dela. Sem vaga (só se a conta da faixa e a reserva divergirem), devolve
    /// o motor sem mexer na faixa: quem chamou abre o endereço na aba que pediu.
    #[cfg(not(target_os = "macos"))]
    #[allow(clippy::too_many_arguments)]
    fn adopt_tab(&mut self, engine: Rc<Engine>, received: async_channel::Receiver<crate::browser::Event>, slot: Rc<Cell<TabId>>, agent: bool,
        url: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), Rc<Engine>> {
        if self.tabs.list().count() >= MAX_TABS { return Err(engine); }
        self.stow_active(cx);
        let Ok(id) = self.tabs.open(Rc::new(RefCell::new(PageTab::blank()))) else { return Err(engine) };
        self.tabs_changed();
        slot.set(id);
        self._drain = Some(Self::drain(slot, received, cx));
        self.engine = Some(Ok(engine.clone()));
        #[cfg(target_os = "linux")]
        { self.engine_agent = agent; }
        #[cfg(not(target_os = "linux"))]
        let _ = agent;
        self.attach(&engine, id, true, cx);
        #[cfg(target_os = "linux")]
        { self.page = engine.page(); }
        if url.is_some() { self.page.url = url; }
        self.show_active(id, window, cx);
        Ok(())
    }

    /// Andamento de um download da aba `tab`. O primeiro aviso abre a linha abaixo da barra; o fim vai à console do
    /// agente com o caminho, que só o app conhece.
    #[cfg(not(target_os = "macos"))]
    fn download_event(&mut self, tab: TabId, item: model::Download, cx: &mut Context<Self>) {
        use model::DownloadState;
        let before = match self.downloads.iter_mut().find(|d| d.item.guid == item.guid) {
            Some(entry) => {
                let before = std::mem::replace(&mut entry.item, item.clone()).state;
                // Começou na aba que a página abriu antes de ela entrar na faixa (número 0).
                let adopted = entry.tab == 0 && tab != 0;
                if adopted { entry.tab = tab; }
                if adopted && self.download_line.as_ref().is_some_and(|(guid, t, _)| *guid == item.guid && *t == 0) {
                    self.download_line = Some((item.guid.clone(), tab, self.tab_url(tab)));
                }
                Some(before)
            }
            None => {
                // A linha é da aba que baixou, com o endereço dela agora: só outro documento nela a tira.
                self.download_line = Some((item.guid.clone(), tab, self.tab_url(tab)));
                self.downloads.push(DownloadEntry { item: item.clone(), tab, at: super::side::now_seconds() });
                None
            }
        };
        trim_downloads(&mut self.downloads, &item.guid);
        if let Some((level, text)) = download_console_line(before.as_ref(), &item) {
            if matches!(item.state, DownloadState::Completed { .. }) { self.downloads_unseen = !self.downloads_open; }
            if let Some(ctl) = self.tab_controller(tab) {
                ctl.on_event("Log.entryAdded", &serde_json::json!({"entry": {"level": level, "text": text}}));
            }
        }
        // Cancelado some da linha; o da lista fica, para o agente ver.
        if item.state == DownloadState::Canceled && self.download_line.as_ref().is_some_and(|(guid, _, _)| *guid == item.guid) {
            self.download_line = None;
        }
        cx.notify();
    }

    /// Endereço da aba `id` agora: a ativa pelos campos do painel.
    #[cfg(not(target_os = "macos"))]
    fn tab_url(&self, id: TabId) -> Option<String> {
        if self.tabs.active() == Some(id) { return self.page.url.clone(); }
        self.tabs.get(id)?.borrow().page.url.clone()
    }

    /// O Cancelar da linha. Qualquer motor do painel serve: o download guarda fora da aba o contexto (Linux) e a operação
    /// (Windows), e a aba que baixava pode já ter fechado.
    #[cfg(not(target_os = "macos"))]
    fn cancel_download(&mut self, guid: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.downloads.iter().find(|d| d.item.guid == guid).map(|d| d.tab) else { return };
        let engine = self.tab_engine(tab).or_else(|| self.engine().cloned())
            .or_else(|| self.tabs.list().find_map(|(_, t)| t.borrow().engine()));
        let Some(engine) = engine else { return };
        #[cfg(target_os = "linux")]
        {
            let (cancel, guid) = (engine.cancel_download(guid), guid.to_owned());
            cx.spawn(async move |this, cx| {
                if let Err(e) = cancel.await {
                    crate::log_line(&format!("[nav] download {guid} nao cancelou: {e}"));
                    let _ = this.update(cx, |this, cx| { this.local_notice = Some(tr("browser_downloads_cancel_failed").replace("{e}", &e)); cx.notify(); });
                }
            }).detach();
        }
        #[cfg(target_os = "windows")]
        if let Err(e) = engine.cancel_download(guid) {
            crate::log_line(&format!("[nav] download {guid} nao cancelou: {e}"));
            self.local_notice = Some(tr("browser_downloads_cancel_failed").replace("{e}", &e));
            cx.notify();
        }
    }

    /// Abrir o arquivo baixado: programa ou script pede confirmação antes; o resto abre direto.
    #[cfg(not(target_os = "macos"))]
    fn open_download(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !risky_file(&path) { return cx.open_with_system(&path); }
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        chrome::confirm_alert(window, cx, tr("browser_downloads_run_title").replace("{file}", &name), tr("browser_downloads_run_body"),
            tr("browser_downloads_run_ok"), ButtonVariant::Danger, move |_, cx| { cx.open_with_system(&path); true });
    }


    /// Motor vivo e controlador ligado: os verbos do `/cmd` já respondem.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn verbs_ready(&self) -> bool { self.controller.is_some() && self.engine().is_some_and(|e| e.alive()) }

    /// Quem navega por `by` usa o contexto do agente remoto: só o canal anfitrião dá um (`agent_proxy`).
    #[cfg(target_os = "linux")]
    fn agent_context(&self, by: By) -> bool { by == By::Agent && self.agent_proxy.is_some() }

    /// O motor de agora (se há) é o do contexto de `by`: a página da pessoa nunca recebe o agente, nem o contrário.
    #[cfg(target_os = "linux")]
    pub(super) fn engine_in(&self, by: By) -> bool { self.engine.is_none() || self.engine_agent == self.agent_context(by) }

    /// A página na tela: o popup aberto, senão a da sessão.
    fn engine(&self) -> Option<&Rc<Engine>> {
        #[cfg(target_os = "linux")]
        if let Some(popup) = &self.popup { return Some(&popup.engine); }
        self.engine.as_ref()?.as_ref().ok()
    }

    /// Evento da página principal da aba `tab`. Com popup aberto ela fica parada atrás dele, e o estado dela é relido
    /// quando ele fecha.
    fn receive(&mut self, tab: TabId, event: crate::browser::Event, window: &mut Window, cx: &mut Context<Self>) {
        use crate::browser::Event;
        let event = match event {
            #[cfg(not(target_os = "macos"))]
            Event::NewTab(new) => return self.page_opened_tab(tab, new, window, cx),
            // Vale para aba escondida também: o pedido veio da página, que não sai do lugar.
            Event::External(url) => return self.open_external(tab, &url, cx),
            #[cfg(target_os = "linux")]
            Event::Copied(text) => return self.page_copied(tab, text, cx),
            Event::TabKey(key) => return self.tab_key(key, window, cx),
            event => event,
        };
        if self.tabs.active() != Some(tab) { return self.receive_hidden(tab, event, window, cx); }
        match event {
            #[cfg(target_os = "linux")]
            Event::Popup(target) => return self.adopt_popup(tab, target, window, cx),
            // A página fechou a si mesma (a vazia que um link `_blank` abriu só para baixar, a de login que terminou): a
            // aba dela sai junto.
            Event::Closed => { if self.tabs.list().count() > 1 { self.close_tab(tab, window, cx); } return; }
            #[cfg(target_os = "linux")]
            _ if self.popup.is_some() => return,
            _ => {}
        }
        self.apply(event, window, cx);
    }

    /// Evento de uma aba escondida: guarda o estado dela para quando voltar à tela. Nada dela aparece no painel.
    fn receive_hidden(&mut self, tab: TabId, event: crate::browser::Event, window: &mut Window, cx: &mut Context<Self>) {
        use crate::browser::Event;
        let Some(slot) = self.tabs.get(tab).cloned() else { return };
        match event {
            Event::State(page) => {
                let moved_on = !page.loading && self.download_line.as_ref().is_some_and(|(_, t, at)| *t == tab && *at != page.url);
                {
                    let mut t = slot.borrow_mut();
                    #[cfg(target_os = "linux")]
                    if t.popup.is_some() { return; }
                    #[cfg(not(target_os = "macos"))]
                    if page.dialog != t.page.dialog && let Some(ctl) = &t.controller {
                        ctl.set_dialog(page.dialog.as_ref().map(|d| (d.kind.clone(), d.message.clone(), d.default.clone())));
                    }
                    t.page = page;
                }
                if moved_on { self.download_line = None; }
                #[cfg(not(target_os = "macos"))]
                self.save_sidecar(cx);
                cx.notify();
            }
            Event::Closed => { if self.tabs.list().count() > 1 { self.close_tab(tab, window, cx); } }
            // Popup de aba escondida não toma a tela; ele fecha junto com a página que o abriu.
            #[cfg(target_os = "linux")]
            Event::Popup(_) => crate::log_line(&format!("nav: popup_hidden_tab: popup da aba escondida {tab} de {} nao adotado", self.key)),
            _ => {}
        }
        let _ = window;
    }

    #[cfg(target_os = "linux")]
    fn receive_popup(&mut self, tab: TabId, event: crate::browser::Event, window: &mut Window, cx: &mut Context<Self>) {
        let event = match event {
            crate::browser::Event::External(url) => return self.open_external(tab, &url, cx),
            crate::browser::Event::Copied(text) => return self.page_copied(tab, text, cx),
            event => event,
        };
        if self.tabs.active() != Some(tab) {
            match event {
                crate::browser::Event::Closed => {
                    self.in_tab(tab, window, cx, |this, active, window, cx| this.close_popup(active, window, cx));
                    self.save_sidecar(cx);
                }
                crate::browser::Event::State(page) => {
                    // Popup que caiu sem o `targetDestroyed`: a página de origem volta já, como na aba da tela.
                    let dead = self.tabs.get(tab).is_some_and(|slot| slot.borrow().popup.as_ref().is_some_and(|p| !p.engine.alive()));
                    if dead {
                        self.in_tab(tab, window, cx, |this, active, window, cx| this.close_popup(active, window, cx));
                    } else if let Some(slot) = self.tabs.get(tab) {
                        slot.borrow_mut().page = page;
                    }
                    self.save_sidecar(cx);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        match event {
            crate::browser::Event::Closed => self.close_popup(true, window, cx),
            event => {
                self.apply(event, window, cx);
                // Popup que caiu ou se soltou sem o `targetDestroyed` não prende o painel nem o agente nele.
                if self.popup.as_ref().is_some_and(|p| !p.engine.alive()) { self.close_popup(true, window, cx); }
            }
        }
    }

    /// Motor próprio no popup; a página da sessão sai da tela e o controlador do agente passa a ele.
    #[cfg(target_os = "linux")]
    fn adopt_popup(&mut self, tab: TabId, target: String, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(origin)) = &self.engine else { return };
        let (events, received) = async_channel::unbounded();
        let (adopting, origin) = (origin.adopt(target, events), Rc::downgrade(origin));
        cx.spawn(async move |this, cx| {
            let adopted = adopting.await;
            let _ = update_in_current_window(&this, cx, |this, window, cx| {
                let engine = match adopted {
                    Ok(engine) => Rc::new(engine),
                    Err(e) if e.starts_with(crate::browser::POPUP_GONE) => return,
                    Err(e) => {
                        eprintln!("[nav] popup da pagina nao abriu: {e}");
                        this.local_notice = Some(tr("browser_popup_failed").replace("{e}", &e));
                        return cx.notify();
                    }
                };
                // A página que abriu o popup foi trocada no meio, ou a aba saiu da tela: ele cai junto (o `Drop` fecha o alvo).
                if this.tabs.active() != Some(tab) { return; }
                if !matches!((&this.engine, origin.upgrade()), (Some(Ok(now)), Some(was)) if Rc::ptr_eq(now, &was)) { return; }
                let drain = cx.spawn(async move |this, cx| {
                    while let Ok(event) = received.recv().await {
                        if !update_in_current_window(&this, cx, |this, window, cx| this.receive_popup(tab, event, window, cx)) {
                            break;
                        }
                    }
                });
                if !engine.alive() { return; }
                this.stop_pick(cx);
                this.drop_viewer();
                let opener = match this.popup.take() {
                    // Popup novo no lugar do anterior, que fecha.
                    Some(old) => old.opener,
                    None => {
                        if let Some(origin) = this.engine() { origin.hide(); }
                        (this.controller.take(), this.cdp.take(), this._activity.take())
                    }
                };
                this.popup = Some(Popup { engine: engine.clone(), opener, _drain: drain });
                this.attach(&engine, tab, true, cx);
                this.apply(crate::browser::Event::State(engine.page()), window, cx);
            });
        }).detach();
    }

    /// Popup fechado (por ele mesmo ou pela pessoa): a página de origem volta com o controlador dela. `active`: a aba
    /// está na tela; escondida, só os campos dela voltam.
    #[cfg(target_os = "linux")]
    fn close_popup(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_none() { return; }
        if active {
            self.stop_pick(cx);
            self.drop_viewer();
        }
        let Some(Popup { opener, .. }) = self.popup.take() else { return };
        (self.controller, self.cdp, self._activity) = opener;
        self.scale.set(0.);
        if let Some(ctl) = self.controller.clone() {
            let hidden = !self.shown || !active;
            cx.spawn(async move |_, _| ctl.set_hidden(hidden).await).detach();
        }
        if let Some(origin) = self.engine() {
            if active && self.shown { drop(origin.wake()); }
            let page = origin.page();
            if active { self.apply(crate::browser::Event::State(page), window, cx); } else { self.page = page; }
        }
        if active && !self.shown { self.schedule_sleep(cx); }
        cx.notify();
    }

    /// A tela remota do celular segue a sessão CDP de um alvo: na troca de página ela sai, e o próximo espectador entra
    /// na que está na tela.
    #[cfg(target_os = "linux")]
    fn drop_viewer(&self) {
        self.end_viewer();
        self.relay.borrow_mut().take();
    }

    fn apply(&mut self, event: crate::browser::Event, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "windows")]
        if let crate::browser::Event::UserInput = event { return self.user_input(cx); }
        #[cfg(target_os = "windows")]
        if let crate::browser::Event::Escape = event { return self.stop_pick(cx); }
        // Mesma textura com o conteúdo novo: a cópia guardada do painel já a pinta, basta a raiz redesenhar e o quadro
        // ser confirmado depois do desenho. Textura nova (primeiro quadro, outro tamanho) redesenha o painel.
        #[cfg(target_os = "linux")]
        if let crate::browser::Event::Frame = event {
            let Some(engine) = self.engine().cloned() else { return };
            let replaced = engine.texture_replaced();
            let weak = Rc::downgrade(&engine);
            window.on_next_frame(move |_, _| if let Some(engine) = weak.upgrade() { engine.frame_seen() });
            // `motion::tick_root` só invalida a janela principal; destacado em outra janela precisa notificar o próprio painel.
            if self.detached || replaced || !crate::motion::tick_root(cx) { cx.notify(); }
            return;
        }
        if let crate::browser::Event::State(page) = event {
            // Quem está digitando no endereço não perde o texto para a página que acabou de carregar.
            let url = page.url.clone().unwrap_or_default();
            if !self.address.focus_handle(cx).is_focused(window) && self.address.read(cx).value() != url {
                self.address.update(cx, |input, cx| input.set_value(url, window, cx));
            } else if self.address.focus_handle(cx).is_focused(window) && page.url != self.page.url {
                self.address_stale = true;
            }
            // A linha do download some quando outro documento carrega de fato; o início de navegação que o próprio
            // download dispara não muda o endereço.
            let shown = self.tabs.active();
            if !page.loading && self.download_line.as_ref().is_some_and(|(_, t, at)| Some(*t) == shown && *at != page.url) { self.download_line = None; }
            if page.url != self.page.url {
                self.local_notice = None;
                // O elemento escolhido é da página em que o modo foi ligado.
                #[cfg(not(target_os = "macos"))]
                self.stop_pick(cx);
            }
            #[cfg(target_os = "linux")]
            if let Some(key) = crate::browser::take_cookie_notice() { self.cookies_status = Some(tr(key)); }
            if page.dialog != self.page.dialog {
                #[cfg(not(target_os = "macos"))]
                if let Some(ctl) = &self.controller { ctl.set_dialog(page.dialog.as_ref().map(|d| (d.kind.clone(), d.message.clone(), d.default.clone()))); }
                if let Some(d) = &page.dialog && d.kind == "prompt" {
                    let default = d.default.clone();
                    self.dialog_input.update(cx, |input, cx| input.set_value(default, window, cx));
                }
            }
            #[cfg(not(target_os = "macos"))]
            let loaded = self.page.loading && !page.loading;
            #[cfg(target_os = "windows")]
            let moved = !page.loading && page.url != self.page.url;
            self.page = page;
            #[cfg(target_os = "linux")]
            if loaded { self.refresh_zoom(cx); }
            #[cfg(target_os = "windows")]
            if (loaded || moved) && let Some(engine) = self.engine() { let history = engine.history(); cx.spawn(async move |_, _| history.await).detach(); }
            #[cfg(not(target_os = "macos"))]
            self.save_sidecar(cx);
            #[cfg(target_os = "linux")]
            self.maybe_autofill(cx);
            #[cfg(not(target_os = "macos"))]
            self.maybe_suggest_login(cx);
        }
        cx.notify();
    }

    /// O arquivo que o hangar-preview lê, gravado fora da thread da tela. A trava serializa as escritas e cada uma grava
    /// o estado mais novo, então o arquivo termina sempre no último.
    #[cfg(not(target_os = "macos"))]
    fn save_sidecar(&self, cx: &mut Context<Self>) {
        // Sem aba nenhuma o navegador está fechando, e quem fecha apaga o sidecar. Teste do painel não grava na pasta
        // `~/.hangar/nav` da máquina, que o hangar-preview de verdade lê.
        let Some(active) = self.tabs.active().filter(|_| !cfg!(test)) else { return };
        let latest = (self.key.clone(), self.tab_rows(), active);
        let slot = self.sidecar.clone();
        *slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(latest);
        cx.background_spawn(async move {
            let current = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((key, rows, active)) = current.as_ref() {
                let rows: Vec<(TabId, &str, &str)> = rows.iter().map(|(id, url, title)| (*id, url.as_str(), title.as_str())).collect();
                crate::browser::server::write_sidecar_tabs(key, &rows, *active);
            }
        }).detach();
    }

    /// Ao terminar de carregar uma página https cuja origem tem senha salva no Chrome, preenche o login — só com a opção
    /// ligada nas Configurações. Uma vez por URL (o evento de estado repete em SPA). A leitura e a decifração rodam em
    /// thread de fundo; a senha em claro só vive aqui e no campo da página.
    #[cfg(target_os = "linux")]
    fn maybe_autofill(&mut self, cx: &mut Context<Self>) {
        if self.page.loading || !crate::appearance::get().chrome_autofill {
            return;
        }
        let Some(url) = self.page.url.clone() else { return };
        if self.last_fill.as_deref() == Some(url.as_str()) {
            return;
        }
        let Ok(parsed) = url::Url::parse(&url) else { return };
        if parsed.scheme() != "https" {
            return;
        }
        let origin = parsed.origin().ascii_serialization();
        let Some(cdp) = self.cdp.clone() else { return };
        self.last_fill = Some(url.clone());
        let page = url.clone();
        let fetch = cx.background_executor().spawn(async move { crate::browser::chrome_import::credentials_for(&page) });
        cx.spawn(async move |this, cx| {
            let Some((user, pass)) = fetch.await.into_iter().next() else { return };
            let js = crate::browser::inject_login_js(&origin, &user, &pass);
            let params = serde_json::json!({"expression": js, "returnByValue": true});
            // SPA desenha o formulário depois do carregamento: tenta algumas vezes, para na que achou o campo de senha.
            for wait in [0u64, 1500, 4000] {
                if wait > 0 {
                    cx.background_executor().timer(std::time::Duration::from_millis(wait)).await;
                }
                // Redirect ou navegação desde a leitura: a senha era da página anterior, não desta.
                if !this.read_with(cx, |this, _| this.page.url.as_deref() == Some(url.as_str())).unwrap_or(false) {
                    break;
                }
                match cdp.call("Runtime.evaluate", params.clone()).await {
                    Ok(v) => {
                        // Exceção no script (ou página morta) não é "sem campo de senha": loga e para de tentar. Só a
                        // classe e o texto: o resto do detalhe pode trazer a expressão, que tem a senha.
                        if let Some(detail) = v.get("exceptionDetails") {
                            let class = detail["exception"]["className"].as_str().unwrap_or("?");
                            let text = detail["text"].as_str().unwrap_or("");
                            eprintln!("[nav] autofill: exceção no script da página: {class}: {text}");
                            let _ = this.update(cx, |this, cx| { this.local_notice = Some(tr("browser_autofill_failed")); cx.notify(); });
                            break;
                        }
                        if v["result"]["value"].as_bool() == Some(true) {
                            break;
                        }
                    }
                    Err(e) => {
                        eprintln!("[nav] autofill: Runtime.evaluate falhou: {e}");
                        let _ = this.update(cx, |this, cx| { this.local_notice = Some(tr("browser_autofill_failed")); cx.notify(); });
                        break;
                    }
                }
            }
        }).detach();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.address.read(cx).value().to_string();
        match model::normalize_address(&text) {
            Err(key) => self.invalid = Some(tr(key)),
            Ok(url) => {
                // A linha do login fala do site em que foi pedida: some quando a pessoa vai a outro endereço, nunca num
                // redirect da página nem com importação, pedido do agente ou escolha de perfil ainda abertos.
                #[cfg(not(target_os = "macos"))]
                {
                    #[cfg(target_os = "linux")]
                    let picking = !self.cookie_sources.is_empty();
                    #[cfg(not(target_os = "linux"))]
                    let picking = false;
                    if !self.importing && !self.import_pending && self.login_request.is_none() && self.login_reply.is_none() && !picking {
                        self.cookies_status = None;
                    }
                }
                self.go(url, By::User, window, cx)
            }
        }
        cx.notify();
    }

    /// Navega, ou faz o motor nascer e navega quando ele ficar pronto.
    pub(super) fn go(&mut self, url: String, by: By, window: &mut Window, cx: &mut Context<Self>) {
        self.go_tab(self.active_id(), true, url, by, window, cx);
    }

    /// `go` na aba `tab`, que está nos campos do painel; `active`: ela está na tela (`in_tab`).
    fn go_tab(&mut self, tab: TabId, active: bool, url: String, by: By, window: &mut Window, cx: &mut Context<Self>) {
        if active { self.invalid = None; }
        // Popup que caiu sem fechar não leva junto a página da sessão.
        #[cfg(target_os = "linux")]
        if self.popup.as_ref().is_some_and(|p| !p.engine.alive()) { self.close_popup(active, window, cx); }
        // Motor que falhou (ou o Chromium que caiu) volta a ser tentado no próximo `open`.
        #[cfg(not(target_os = "macos"))]
        if matches!(&self.engine, Some(Err(_))) || self.engine().is_some_and(|e| !e.alive()) { self.drop_engine_in(active); }
        // Pessoa e agente remoto não dividem página: quem chega pelo outro contexto troca o motor desta aba só.
        // Segura o processo Chromium por um instante para reaproveitá-lo em vez de fechar e reabrir (o que batia no SingletonLock).
        #[cfg(target_os = "linux")]
        if !self.engine_in(by) {
            crate::browser::Engine::hold_panel_briefly(cx);
            self.drop_engine_in(active);
        }
        if self.engine.is_some() {
            self.navigate(url, by, active, window, cx);
            #[cfg(target_os = "linux")]
            if !active { self.schedule_tab_sleep(tab, cx); } else if !self.shown { self.schedule_sleep(cx); }
        } else if self.starting.replace((url, by)).is_none() {
            // Enter repetido enquanto o motor nasce só troca o endereço pendente.
            self.start(tab, window, cx);
        }
    }

    /// `active`: a aba está na tela; escondida, só a página navega, sem mexer na barra.
    fn navigate(&mut self, url: String, by: By, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine() else { return };
        engine.load(&url);
        if !active { return; }
        // O agente não apaga o endereço que a pessoa está digitando; o `State` da página o atualiza quando ela sair dali.
        if by == By::User || !self.address.focus_handle(cx).is_focused(window) {
            if by == By::User { self.address_stale = false; }
            self.address.update(cx, |input, cx| input.set_value(url, window, cx));
        } else {
            self.address_stale = true;
        }
        if by == By::User && self.shown { self.focus.focus(window, cx); }
    }

    /// Resposta ao `RefreshProxy`, com o proxy já relido: o motor que esperava nasce agora.
    #[cfg(target_os = "linux")]
    pub(super) fn proxy_reread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting.is_none() || self.engine.is_some() { return; }
        self.proxy_reread = true;
        self.start(self.active_id(), window, cx);
    }

    /// No Windows e no macOS todas as abas nascem pelo mesmo `Starter`, guardado na primeira.
    #[cfg(not(target_os = "linux"))]
    fn starter(&mut self, window: &mut Window, cx: &mut Context<Self>)
        -> Result<Rc<dyn Fn(async_channel::Sender<crate::browser::Event>, DownloadSink) -> Result<Engine, String>>, String> {
        if let Some(starter) = &self.starter { return Ok(starter.clone()); }
        let starter = Engine::prepare(window, cx)?;
        #[cfg(target_os = "windows")]
        let starter = starter.with_room(self.room.clone());
        let start: Rc<dyn Fn(async_channel::Sender<crate::browser::Event>, DownloadSink) -> Result<Engine, String>> =
            Rc::new(move |events, downloads| starter.start(events, downloads));
        self.starter = Some(start.clone());
        Ok(start)
    }

    /// O motor da aba `tab` (a que está nos campos do painel agora) nasce; o resultado volta à aba, esteja ela na tela
    /// ou não.
    fn start(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        let agent = self.starting.as_ref().is_some_and(|(_, by)| self.agent_context(*by));
        // Erro guardado de antes (sem conexão com a máquina, por exemplo) não decide "Tentar de novo": o `Hangar` relê.
        #[cfg(target_os = "linux")]
        if !std::mem::take(&mut self.proxy_reread) && matches!(if agent { &self.agent_proxy } else { &self.proxy }, Some(Err(_))) {
            cx.emit(PanelEvent::RefreshProxy { key: self.key.clone(), agent });
            return;
        }
        #[cfg(target_os = "linux")]
        let starter = Engine::prepare(window, cx);
        #[cfg(not(target_os = "linux"))]
        let starter = self.starter(window, cx);
        let (events, received) = async_channel::unbounded();
        let slot = Rc::new(Cell::new(tab));
        let downloads = self.download_sink(slot.clone());
        self._drain = Some(Self::drain(slot, received, cx));
        #[cfg(target_os = "linux")]
        let proxy = match agent {
            true => self.agent_proxy.clone().map(|p| p.map(|port| (port, crate::socks::AGENT_BYPASS))),
            false => self.proxy.clone().map(|p| p.map(|port| (port, crate::socks::BYPASS))),
        }.transpose();
        self._start = Some(cx.spawn(async move |this, cx| {
            // Corpo da tarefa, fora de `update`: a App não está emprestada, então o laço de mensagens que o WebView2
            // roda até nascer pode executar outras tarefas da GPUI sem pânico.
            // No Linux o motor nasce sem travar a interface; o WebView2 nasce numa chamada síncrona.
            #[cfg(target_os = "linux")]
            let engine = match starter.and_then(|starter| proxy.map(|proxy| (starter, proxy))) {
                Ok((starter, proxy)) => starter.start_in(proxy, events, downloads).await,
                Err(e) => Err(e),
            }.map(Rc::new);
            #[cfg(not(target_os = "linux"))]
            let engine = starter.and_then(|start| start(events, downloads)).map(Rc::new);
            if let Err(e) = &engine { eprintln!("[nav] motor do navegador falhou: {e}"); }
            // Painel ou aba fechados no meio: o motor cai junto com o resultado.
            let _ = update_in_current_window(&this, cx, |this, window, cx| {
                this.in_tab(tab, window, cx, |this, active, window, cx| {
                    #[cfg(target_os = "linux")]
                    { this.engine_agent = agent; }
                    this.started(tab, active, engine, window, cx);
                });
                if this.tabs.active() != Some(tab) {
                    #[cfg(not(target_os = "macos"))]
                    this.save_sidecar(cx);
                }
            });
        }));
    }

    /// Fim do `start`, com a aba `tab` nos campos do painel.
    fn started(&mut self, tab: TabId, active: bool, engine: Result<Rc<Engine>, String>, window: &mut Window, cx: &mut Context<Self>) {
        self.engine = Some(engine);
        // O motor novo conta os avisos do zero.
        self.dismissed_notice = 0;
        #[cfg(not(target_os = "macos"))]
        if let Some(Ok(engine)) = &self.engine { let engine = engine.clone(); self.attach(&engine, tab, active, cx); }
        // Motor que não nasceu guarda o endereço pedido: é o que "Tentar de novo" volta a abrir.
        match self.starting.take() {
            // O pedido trocou de dono enquanto o motor nascia: a página não abre no contexto do outro.
            #[cfg(target_os = "linux")]
            Some((url, by)) if self.engine().is_some() && !self.engine_in(by) => {
                crate::browser::Engine::hold_panel_briefly(cx);
                self.drop_engine_in(active);
                self.go_tab(tab, active, url, by, window, cx)
            }
            Some((url, by)) if self.engine().is_some() => self.navigate(url, by, active, window, cx),
            Some((url, _)) => self.page.url = Some(url),
            None => {}
        }
        #[cfg(not(target_os = "macos"))]
        if self.import_tab.map_or(active, |t| t == tab) && std::mem::take(&mut self.import_pending) {
            self.import_tab = None;
            // O agente que desistiu enquanto o motor nascia não recebe mais nada: nem lê o perfil por ele.
            if self.login_reply.as_ref().is_some_and(|(_, reply)| reply.is_canceled()) {
                self.login_reply = None;
                self.cookies_status = None;
            } else if self.cdp.is_some() { self.import_chrome_login(window, cx) } else {
                let reason = match &self.engine { Some(Err(e)) => e.clone(), _ => "o navegador nao subiu".into() };
                self.finish_login(Err(reason.clone()));
                self.cookies_status = Some(tr("browser_cookies_error").replace("{e}", &reason));
            }
        }
        // Com a tela remota aberta, a página que acabou de nascer na aba da tela passa a ser a dela.
        #[cfg(target_os = "linux")]
        {
            if active && self.viewer.borrow().is_some() && self.relay.borrow().is_none() { self.move_viewer(tab, cx); }
            if self.engine().is_some() {
                if !active { self.schedule_tab_sleep(tab, cx); } else if !self.shown { self.schedule_sleep(cx); }
            }
        }
        // No Windows o `attach` já pôs o CDP novo no repasse; falta repetir nele o screencast que o celular pediu.
        #[cfg(target_os = "windows")]
        if active && self.viewer.borrow().is_some() { self.move_viewer(tab, cx); }
        #[cfg(target_os = "macos")]
        let _ = (tab, window);
        cx.notify();
    }

    /// Liga o controlador do hangar-preview ao CDP do motor recém-nascido da aba `tab`, que está nos campos do painel;
    /// `active`: ela está na tela.
    #[cfg(not(target_os = "macos"))]
    fn attach(&mut self, engine: &Rc<Engine>, tab: TabId, active: bool, cx: &mut Context<Self>) {
        use crate::browser::control::{CdpPage, Controller, EVENTS};
        let cdp = engine.cdp();
        let ctl = Rc::new(Controller::new(CdpPage { cdp: cdp.clone(), executor: cx.background_executor().clone() }, !self.shown || !active));
        for event in EVENTS {
            let weak = Rc::downgrade(&ctl);
            if let Err(e) = cdp.on(event, move |params| if let Some(ctl) = weak.upgrade() { ctl.on_event(event, &params) }) {
                eprintln!("[nav] evento {event} sem ouvinte: {e}");
            }
        }
        // No Windows o repasse da tela remota é o CDP do próprio motor: cada aba ouve o seu, e só a da tela entrega.
        #[cfg(target_os = "windows")]
        {
            self.listen_relay(&cdp, tab);
            if active { *self.relay.borrow_mut() = Some(cdp.clone()); self.relayed.set(tab); }
        }
        // Os ouvintes da escolha leem o estado do painel, que é o da aba na tela: a escondida não desliga a escolha dela.
        if active { self.listen_pick(&cdp, cx); } else {
            let picking = std::mem::take(&mut self.pick);
            self.listen_pick(&cdp, cx);
            self.pick = picking;
        }
        self.listen_file_chooser(&cdp, &ctl, cx);
        let (activity, acted) = async_channel::unbounded();
        ctl.on_activity(move |a| { let _ = activity.try_send(a); });
        let (answer, answers) = async_channel::unbounded::<(bool, Option<String>, futures::channel::oneshot::Sender<Result<(), String>>)>();
        ctl.on_dialog_answer(move |accept, text, done| { let _ = answer.try_send((accept, text, done)); });
        // O diálogo é o da página deste controlador, esteja a aba dela na tela ou não.
        let page = Rc::downgrade(engine);
        cx.spawn(async move |_, _| {
            while let Ok((accept, text, done)) = answers.recv().await {
                let call = page.upgrade().map(|e| e.answer_dialog(accept, text.as_deref()));
                let _ = done.send(match call { Some(call) => call.await, None => Err("o navegador fechou".into()) });
            }
        }).detach();
        let (error, errors) = async_channel::unbounded();
        ctl.on_page_error(move |e| { let _ = error.try_send(e); });
        (self.page_errors, self.error_count, self.errors_open) = (Default::default(), 0, false);
        cx.spawn(async move |this, cx| {
            while let Ok(e) = errors.recv().await {
                if this.update(cx, |this, cx| this.page_error_in(tab, e, cx)).is_err() { break; }
            }
        }).detach();
        #[cfg(target_os = "linux")]
        {
            let (screen, screens) = async_channel::unbounded();
            ctl.on_layout(move |s| { let _ = screen.try_send(s); });
            self.emulated = None;
            cx.spawn(async move |this, cx| {
                while let Ok(s) = screens.recv().await {
                    let screen = s.map(|(w, h)| (w as f32, h as f32));
                    let applied = this.update(cx, |this, cx| {
                        if this.tabs.active() == Some(tab) { this.emulated = screen; this.refresh_zoom(cx); cx.notify(); }
                        else if let Some(slot) = this.tabs.get(tab) { slot.borrow_mut().emulated = screen; }
                    });
                    if applied.is_err() { break; }
                }
            }).detach();
        }
        // Motor refeito começa sem pausa: a pausa era do motor que caiu. Com outras abas a pausa é do navegador todo, e a
        // aba nova também fica parada.
        if self.tabs.list().count() <= 1 { self.paused = None; } else if self.paused.is_some() { ctl.set_paused(true); }
        self._activity = Some(cx.spawn(async move |this, cx| {
            while let Ok(a) = acted.recv().await {
                if this.update(cx, |this, cx| this.agent_acted(tab, &a, cx)).is_err() { break; }
            }
        }));
        let setup = ctl.clone();
        cx.spawn(async move |_, _| setup.start().await).detach();
        self.controller = Some(ctl);
        self.cdp = Some(cdp);
        #[cfg(target_os = "linux")]
        self.scale.set(0.);
    }

    /// A página pediu arquivo (`input[type=file]`): o Chromium sem janela não mostra seletor nenhum, e o do sistema abre
    /// aqui, com o painel à vista; o que a pessoa escolher vai à página. O seletor que o `upload` do agente abriu fica
    /// com ele, e também o que abre durante um verbo do agente ou com o painel escondido: a resposta do clique diz ao
    /// agente como entregar os arquivos.
    #[cfg(not(target_os = "macos"))]
    fn listen_file_chooser(&self, cdp: &Rc<crate::browser::cdp::Cdp>, ctl: &Rc<crate::browser::control::Controller<crate::browser::control::CdpPage>>,
        cx: &mut Context<Self>) {
        let (opened, choosers) = async_channel::unbounded::<serde_json::Value>();
        let agent = Rc::downgrade(ctl);
        let listened = cdp.on("Page.fileChooserOpened", move |params| {
            if agent.upgrade().is_some_and(|ctl| ctl.awaits_chooser()) { return; }
            let _ = opened.try_send(params);
        });
        if let Err(e) = listened { eprintln!("[nav] evento Page.fileChooserOpened sem ouvinte: {e}"); }
        // No Windows o WebView2 mostra o seletor dele, e o `upload` só pega o que ele mesmo abre.
        #[cfg(target_os = "linux")]
        {
            let intercept = cdp.call("Page.setInterceptFileChooserDialog", serde_json::json!({"enabled": true}));
            cx.spawn(async move |_, _| if let Err(e) = intercept.await { eprintln!("[nav] seletor de arquivo sem interceptação: {e}") }).detach();
        }
        // O `backendNodeId` só vale na página que abriu o seletor: motor refeito no meio descarta o pedido.
        let (origin_ctl, origin_cdp) = (Rc::downgrade(ctl), Rc::downgrade(cdp));
        let same = move |this: &Self| this.controller.as_ref().is_some_and(|c| origin_ctl.upgrade().is_some_and(|o| Rc::ptr_eq(c, &o)))
            && this.cdp.as_ref().is_some_and(|c| origin_cdp.upgrade().is_some_and(|o| Rc::ptr_eq(c, &o)));
        cx.spawn(async move |this, cx| {
            while let Ok(params) = choosers.recv().await {
                let Some(node) = params["backendNodeId"].as_i64() else { continue };
                let options = PathPromptOptions { files: true, directories: false, multiple: params["mode"] == "selectMultiple", prompt: None };
                let Ok(prompt) = this.update(cx, |this, cx| (same(this) && this.shown && this.agent_running == 0).then(|| {
                    if let Some(ctl) = &this.controller { ctl.forget_chooser(); }
                    cx.prompt_for_paths(options)
                })) else { break };
                let Some(prompt) = prompt else { continue };
                let paths = match prompt.await {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => continue,
                    Ok(Err(e)) => { eprintln!("[nav] seletor de arquivo do sistema falhou: {e}"); continue }
                    Err(_) => continue,
                };
                let files: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                let Ok(call) = this.update(cx, |this, _| this.cdp.as_ref().filter(|_| same(this))
                    .map(|cdp| cdp.call("DOM.setFileInputFiles", serde_json::json!({"files": files, "backendNodeId": node})))) else { break };
                if let Some(call) = call && let Err(e) = call.await {
                    let _ = this.update(cx, |this, cx| { this.local_notice = Some(tr("browser_upload_failed").replace("{e}", &e)); cx.notify(); });
                }
            }
        }).detach();
    }

    /// Entrega ao espectador atual os eventos que a tela remota acompanha, só enquanto a aba `tab` é a da tela remota.
    #[cfg(not(target_os = "macos"))]
    fn listen_relay(&self, cdp: &Rc<crate::browser::cdp::Cdp>, tab: TabId) {
        for event in crate::browser::relay::WATCHED {
            let (viewer, page, relayed) = (Rc::downgrade(&self.viewer), Rc::downgrade(cdp), self.relayed.clone());
            let listened = cdp.on(event, move |params| {
                let Some(viewer) = viewer.upgrade() else { return };
                let unsent = match viewer.borrow().as_ref().filter(|_| relayed.get() == tab) {
                    Some(viewer) => viewer.deliver(event, &params),
                    None => crate::browser::relay::frame_id(event, &params),
                };
                // Quadro sem entrega também é confirmado: sem o ack o Chromium para o screencast.
                if let (Some(id), Some(page)) = (unsent, page.upgrade()) {
                    drop(page.call("Page.screencastFrameAck", serde_json::json!({"sessionId": id})));
                }
            });
            if let Err(e) = listened { eprintln!("[nav] evento {event} sem ouvinte: {e}"); }
        }
    }

    /// Sessão própria do espectador na aba `tab` (Linux): ouvintes e os quadros direto do pipe ao socket.
    #[cfg(target_os = "linux")]
    fn relay_session(&self, session: &Rc<crate::browser::cdp::Cdp>, tab: TabId) {
        self.listen_relay(session, tab);
        self.relayed.set(tab);
        // Os quadros do espectador vão do pipe direto ao socket; o resto passa pela interface.
        let (frames, ack) = (self.frames.clone(), session.browser().acker(session.id()));
        session.browser().sink(session.id(), Box::new(move |params| {
            let events = frames.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            let unsent = match events {
                Some(events) => crate::browser::relay::deliver(&events, "Page.screencastFrame", &params),
                None => params["sessionId"].as_i64(),
            };
            if let Some(id) = unsent { ack(id.into()); }
        }));
        *self.relay.borrow_mut() = Some(session.clone());
    }

    /// A tela remota segue a aba que entrou: sem desligar o espectador, o repasse passa à página dela, o screencast que o
    /// celular pediu recomeça nela e ele recebe o endereço novo.
    #[cfg(not(target_os = "macos"))]
    fn move_viewer(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.relayed.set(tab);
        let watching = self.viewer.borrow().is_some();
        let url = self.page.url.clone().unwrap_or_default();
        let start = self.screencast.borrow().clone();
        #[cfg(target_os = "windows")]
        {
            let old = self.relay.borrow_mut().take();
            let same = matches!((&old, &self.cdp), (Some(old), Some(now)) if Rc::ptr_eq(old, now));
            if watching && !same && let Some(old) = old { drop(old.call("Page.stopScreencast", serde_json::json!({}))); }
            *self.relay.borrow_mut() = self.cdp.clone();
            if watching && let (Some(cdp), Some(params)) = (self.cdp.clone(), start) { drop(cdp.call("Page.startScreencast", params)); }
            let _ = cx;
        }
        #[cfg(target_os = "linux")]
        {
            // A sessão da aba que saiu cai inteira, e o screencast dela junto.
            self.relay.borrow_mut().take();
            if watching && let Some(engine) = self.engine() {
                let opening = engine.viewer_session();
                cx.spawn(async move |this, cx| {
                    let session = match opening.await {
                        Ok(session) => session,
                        Err(e) => return eprintln!("[nav] tela remota sem sessao na aba {tab}: {e}"),
                    };
                    let _ = this.update(cx, |panel, _| {
                        // Outra troca chegou antes: a sessão desta cai aqui.
                        if panel.tabs.active() != Some(tab) || panel.relay.borrow().is_some() || panel.viewer.borrow().is_none() { return; }
                        panel.relay_session(&session, tab);
                        if let Some(params) = start { drop(session.call("Page.startScreencast", params)); }
                    });
                }).detach();
            }
        }
        if watching { self.deliver_navigated(&url); }
    }

    /// `Page.frameNavigated` sintético com o endereço da aba que entrou: o celular troca a barra sem esperar a página.
    #[cfg(not(target_os = "macos"))]
    fn deliver_navigated(&self, url: &str) {
        if let Some(viewer) = self.viewer.borrow().as_ref() {
            let params = crate::browser::relay::navigated(url);
            // Não é quadro: nada a confirmar.
            let _ = viewer.deliver("Page.frameNavigated", &params);
        }
    }

    /// Guarda o pedido de screencast do celular que passa pelo repasse.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn remember_screencast(&self, method: &str, params: &serde_json::Value) {
        crate::browser::relay::remember(&mut self.screencast.borrow_mut(), method, params);
    }

    /// Motor que falhou ou cujo Chromium caiu: some com tudo o que falava com ele, e o próximo `open` o refaz.
    #[cfg(not(target_os = "macos"))]
    fn drop_engine(&mut self) { self.drop_engine_in(true); }

    /// `active`: a aba está na tela; a escondida não leva a tela remota nem a escolha de elemento, que são da ativa.
    #[cfg(not(target_os = "macos"))]
    fn drop_engine_in(&mut self, active: bool) {
        #[cfg(target_os = "linux")]
        { self.popup = None; }
        if active {
            self.end_viewer();
            self.relay.borrow_mut().take();
            self.pick.reset();
        }
        self.controller = None;
        self.cdp = None;
        self.engine = None;
    }

    /// Espectador novo da tela remota; o anterior recebe o aviso de que outro aparelho assumiu.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn watch(&self, viewer: crate::browser::relay::Viewer, reply: futures::channel::oneshot::Sender<Result<(), String>>, cx: &mut Context<Self>) {
        if self.cdp.is_none() {
            let _ = reply.send(Err(format!("erro: o navegador da sessao {} ainda esta iniciando, tente de novo em instantes", self.key)));
            return;
        }
        // No Linux o espectador tem sessão própria no alvo, criada no primeiro; sem travar a interface.
        #[cfg(target_os = "linux")]
        if self.relay.borrow().is_none() {
            let Some(engine) = self.engine() else { let _ = reply.send(Err(format!("erro: a sessao {} nao tem navegador aberto", self.key))); return };
            let (opening, tab) = (engine.viewer_session(), self.active_id());
            cx.spawn(async move |this, cx| {
                let opened = opening.await.map_err(|e| format!("erro: tela remota sem sessao no navegador: {e}"));
                let answer = this.update(cx, |panel, cx| opened.map(|session| {
                    let moved = panel.tabs.active() != Some(tab);
                    if panel.relay.borrow().is_none() && !moved { panel.relay_session(&session, tab); }
                    panel.take_viewer(viewer);
                    // A aba trocou enquanto a sessão abria: o espectador já entra na que está na tela.
                    if moved && let Some(now) = panel.tabs.active() { panel.move_viewer(now, cx); }
                })).unwrap_or_else(|_| Err("erro: o navegador fechou".into()));
                let _ = reply.send(answer);
            }).detach();
            return;
        }
        let _ = cx;
        self.take_viewer(viewer);
        let _ = reply.send(Ok(()));
    }

    #[cfg(not(target_os = "macos"))]
    fn take_viewer(&self, viewer: crate::browser::relay::Viewer) {
        self.set_frames(Some(viewer.frames.clone()));
        if let Some(old) = self.viewer.borrow_mut().replace(viewer) { old.detach(crate::browser::relay::REPLACED); }
    }

    #[cfg(not(target_os = "macos"))]
    fn set_frames(&self, events: Option<async_channel::Sender<crate::browser::relay::ViewerEvent>>) {
        #[cfg(target_os = "linux")]
        { *self.frames.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = events; }
        #[cfg(not(target_os = "linux"))]
        let _ = events;
    }

    /// O espectador `id` saiu: o screencast para, a menos que outro já o tenha substituído.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn unwatch(&self, id: u64) {
        let mut viewer = self.viewer.borrow_mut();
        if viewer.as_ref().is_none_or(|v| v.id != id) { return; }
        *viewer = None;
        self.set_frames(None);
        // No Linux a sessão do espectador cai inteira, e o screencast dela junto.
        #[cfg(target_os = "linux")]
        self.relay.borrow_mut().take();
        #[cfg(target_os = "windows")]
        if let Some(cdp) = &self.cdp { drop(cdp.call("Page.stopScreencast", serde_json::json!({}))); }
    }

    /// Navegador fechando: quem olha recebe o fim antes de o painel cair.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn end_viewer(&self) {
        self.set_frames(None);
        if let Some(viewer) = self.viewer.borrow_mut().take() { viewer.detach("target_closed"); }
    }

    /// CDP da tela remota: os comandos repassados do celular vão por ele.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn relay_cdp(&self) -> Option<Rc<crate::browser::cdp::Cdp>> { self.relay.borrow().clone() }

    /// Por que ainda não há controlador: `None` = motor nunca pedido, `Some(Ok)` = nascendo, `Some(Err)` = falhou.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn engine_status(&self) -> Option<Result<(), &str>> {
        match &self.engine {
            Some(Err(e)) => Some(Err(e)),
            Some(Ok(_)) => Some(Ok(())),
            None => self.starting.is_some().then_some(Ok(())),
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn controller(&self) -> Option<Rc<crate::browser::control::Controller<crate::browser::control::CdpPage>>> { self.controller.clone() }

    #[cfg(not(target_os = "macos"))]
    fn set_agent(&mut self, text: Option<String>) {
        if let Some(ctl) = &self.controller { ctl.set_strip_shown(text.is_some()); }
        self.agent = text;
    }

    /// A sessão parou de trabalhar: a faixa vai embora como depois do último verbo.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn set_session_working(&mut self, working: bool, cx: &mut Context<Self>) {
        self.session_working = working;
        if !working && self.agent_running == 0 && self.agent.is_some() { self.schedule_hide(cx); }
    }

    #[cfg(not(target_os = "macos"))]
    fn agent_acted(&mut self, tab: TabId, a: &crate::browser::control::Activity, cx: &mut Context<Self>) {
        // Agiu numa aba escondida (`aba`): a marca fica nela até a pessoa a abrir.
        if self.tabs.active() != Some(tab) && self.tabs.get(tab).is_some() { self.agent_mark = Some(tab); }
        self.set_agent(Some(describe_activity(&self.key, a)));
        self.agent_seq += 1;
        // A atividade chega por canal: o verbo pode já ter terminado, e aí ninguém mais agendaria o sumiço.
        if self.agent_running == 0 { self.schedule_hide(cx); }
        cx.notify();
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn agent_started(&mut self) { self.agent_running += 1; }

    /// Verbo terminou: sem outro em andamento, a faixa some depois de `AGENT_LINGER`, se nenhuma ação nova chegar.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn agent_finished(&mut self, cx: &mut Context<Self>) {
        self.agent_running = self.agent_running.saturating_sub(1);
        #[cfg(target_os = "windows")]
        { self.agent_finished_at = Some(std::time::Instant::now()); }
        // O realce do alvo fica meio segundo depois da ação, se outra não vier antes: o controlador não espera por ele.
        if let Some(cdp) = self.cdp.clone() {
            let seq = self.agent_seq;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                if this.read_with(cx, |this, _| this.agent_seq == seq && this.agent_running == 0).unwrap_or(false) {
                    drop(cdp.call("Overlay.hideHighlight", serde_json::json!({})));
                }
            }).detach();
        }
        if self.agent_running > 0 || self.agent.is_none() { return; }
        self.schedule_hide(cx);
    }

    #[cfg(not(target_os = "macos"))]
    fn schedule_hide(&self, cx: &mut Context<Self>) {
        let seq = self.agent_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AGENT_LINGER).await;
            let _ = this.update(cx, |this, cx| {
                if this.agent_seq != seq || this.agent_running > 0 { return; }
                // Sessão ainda trabalhando: a faixa fica, sem a ação que já acabou; some quando a sessão parar.
                let text = this.session_working.then(|| tr("browser_ctl_using").replace("{session}", this.key.rsplit("::").next().unwrap_or(&this.key)));
                if this.agent != text { this.set_agent(text); cx.notify(); }
            });
        }).detach();
    }

    /// A pausa é do navegador da sessão: vale para o controlador de todas as abas.
    #[cfg(not(target_os = "macos"))]
    fn pause(&mut self, why: Pause, cx: &mut Context<Self>) {
        self.paused = Some(why);
        self.set_paused_everywhere(true);
        cx.notify();
    }

    #[cfg(not(target_os = "macos"))]
    fn resume(&mut self, cx: &mut Context<Self>) {
        self.paused = None;
        self.set_paused_everywhere(false);
        cx.notify();
    }

    #[cfg(not(target_os = "macos"))]
    fn set_paused_everywhere(&self, paused: bool) {
        if let Some(ctl) = &self.controller { ctl.set_paused(paused); }
        let active = self.tabs.active();
        for (_, slot) in self.tabs.list().filter(|(id, _)| Some(*id) != active) {
            if let Some(ctl) = &slot.borrow().controller { ctl.set_paused(paused); }
        }
    }

    /// Clique ou tecla da pessoa na página com o agente agindo: ela assumiu, e o agente para na hora.
    #[cfg(not(target_os = "macos"))]
    fn user_input(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        { self.gesture = self.tabs.active().map(|tab| (tab, EXTERNAL_EPOCH.elapsed())); }
        #[cfg(target_os = "windows")]
        if self.agent_running > 0 || self.agent_finished_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400)) { return; }
        if self.agent.is_some() && self.paused.is_none() { self.pause(Pause::TookOver, cx); }
    }

    /// Faixa entre a barra e a página: o agente agindo (Pausar, Assumir) ou parado pela pessoa (Retomar).
    #[cfg(not(target_os = "macos"))]
    fn render_agent(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = |id: &'static str, color: Hsla| div().id(id).flex_shrink_0().flex().items_center().gap_2().px_3().py(px(5.))
            .bg(color.opacity(0.2)).border_b_1().border_color(color.opacity(0.45)).text_size(px(12.)).role(Role::Status)
            .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(color));
        let label = |text: String| div().flex_1().min_w_0().truncate().child(text);
        if let Some(why) = self.paused {
            let text = tr(if why == Pause::Asked { "browser_ctl_paused" } else { "browser_ctl_took_over" });
            return Some(strip("browser-agent-paused", theme::warning()).child(label(text))
                .child(Button::new("browser-agent-resume").outline().small().label(tr("browser_ctl_resume"))
                    .on_click(cx.listener(|this, _, _, cx| this.resume(cx))))
                .into_any_element());
        }
        let text = self.agent.clone()?;
        Some(strip("browser-agent", theme::accent()).child(label(text))
            .child(Button::new("browser-agent-pause").outline().small().label(tr("browser_ctl_pause"))
                .on_click(cx.listener(|this, _, _, cx| this.pause(Pause::Asked, cx))))
            .child(Button::new("browser-agent-take").outline().small().label(tr("browser_ctl_take"))
                .on_click(cx.listener(|this, _, window, cx| { this.pause(Pause::TookOver, cx); this.focus.focus(window, cx); })))
            .into_any_element())
    }

    /// Recarregar e "Tentar de novo": motor caído ou que não nasceu volta a nascer no mesmo endereço (`go` o refaz);
    /// com erro de carga, o endereço que falhou é carregado de novo, porque a página atual é a de erro.
    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // No Windows a página que caiu volta no mesmo WebView2, sem perder o histórico.
        #[cfg(target_os = "windows")]
        if let Some(engine) = self.engine() && !engine.alive() {
            engine.revive();
            if let Some(ctl) = &self.controller { ctl.reset_domains(); }
            return cx.notify();
        }
        // Fora do macOS o `go` já refaz o motor que falhou; aqui vale para todos.
        if matches!(&self.engine, Some(Err(_))) { self.engine = None; }
        let dead = !matches!(&self.engine, Some(Ok(e)) if e.alive());
        let url = self.page.url.clone().or_else(|| self.starting.as_ref().map(|(u, _)| u.clone()));
        match (dead || self.page.error.is_some(), url) {
            (true, Some(url)) => self.go(url, By::User, window, cx),
            _ => if let Some(engine) = self.engine() { engine.reload() },
        }
        cx.notify();
    }

    /// A página copiou um texto. Só vale logo depois de um gesto da pessoa nela: site sozinho e clique do agente não
    /// trocam o que ela tem copiado.
    #[cfg(target_os = "linux")]
    fn page_copied(&self, tab: TabId, text: String, cx: &mut Context<Self>) {
        if !may_copy(self.gesture, tab, EXTERNAL_EPOCH.elapsed()) {
            return crate::log_line("nav: copia pedida pela pagina sem gesto da pessoa; recusada");
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    #[cfg(target_os = "linux")]
    fn copy_selection(&self, cx: &mut Context<Self>) {
        let Some(cdp) = self.cdp.clone() else { return };
        let call = cdp.call("Runtime.evaluate", serde_json::json!({"expression": format!("{}(document.activeElement)", model::SELECTED_TEXT), "returnByValue": true}));
        cx.spawn(async move |_, cx| {
            match call.await {
                Ok(r) => if let Some(text) = r["result"]["value"].as_str().filter(|t| !t.is_empty()) {
                    let _ = cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned())));
                },
                Err(e) => eprintln!("[nav] copiar da pagina falhou: {e}"),
            }
        }).detach();
    }

    /// Erro da página da aba `tab`: o selo é o da ativa; o da escondida espera ela voltar.
    #[cfg(not(target_os = "macos"))]
    fn page_error_in(&mut self, tab: TabId, error: Option<String>, cx: &mut Context<Self>) {
        if self.tabs.active() == Some(tab) { return self.page_error(error, cx); }
        let Some(slot) = self.tabs.get(tab) else { return };
        let mut t = slot.borrow_mut();
        match error {
            Some(line) => {
                t.error_count += 1;
                t.page_errors.push_back(error_text(&line));
                if t.page_errors.len() > ERRORS_KEPT { t.page_errors.pop_front(); }
            }
            None => (t.page_errors, t.error_count, t.errors_open) = (Default::default(), 0, false),
        }
    }

    fn page_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        match error {
            Some(line) => {
                self.error_count += 1;
                self.page_errors.push_back(error_text(&line));
                if self.page_errors.len() > ERRORS_KEPT { self.page_errors.pop_front(); }
            }
            None if self.error_count == 0 => return,
            None => (self.page_errors, self.error_count, self.errors_open) = (Default::default(), 0, false),
        }
        cx.notify();
    }

    /// Print da página em PNG, que o `Hangar` anexa à mensagem da sessão.
    #[cfg(not(target_os = "macos"))]
    fn send_shot(&mut self, cx: &mut Context<Self>) {
        let Some(cdp) = self.cdp.clone().filter(|_| !self.shooting) else { return };
        self.shooting = true;
        cx.notify();
        let shot = cdp.call("Page.captureScreenshot", serde_json::json!({"format": "png"}));
        cx.spawn(async move |this, cx| {
            use base64::Engine as _;
            // Página com diálogo aberto ou travada não responde: sem prazo o botão ficava ocupado para sempre.
            let timer = cx.background_executor().timer(std::time::Duration::from_secs(15));
            let shot = match futures::future::select(std::pin::pin!(shot), std::pin::pin!(timer)).await {
                futures::future::Either::Left((r, _)) => r,
                futures::future::Either::Right(_) => Err(tr("browser_shot_timeout")),
            };
            let bytes = shot.and_then(|r| base64::engine::general_purpose::STANDARD
                .decode(r["data"].as_str().unwrap_or("")).map_err(|e| e.to_string())).and_then(|b| if b.is_empty() { Err("vazio".into()) } else { Ok(b) });
            let _ = this.update(cx, |this, cx| {
                this.shooting = false;
                match bytes {
                    Ok(bytes) => cx.emit(PanelEvent::Shot { key: this.key.clone(), bytes }),
                    Err(e) => this.local_notice = Some(tr("browser_shot_failed").replace("{e}", &e)),
                }
                cx.notify();
            });
        }).detach();
    }

    /// Faixa de abas acima da barra, sempre à vista: título (ou endereço), × por aba, `+`, e a marca do agente na aba
    /// escondida onde ele agiu por último.
    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.tabs.active();
        let tabs = self.tab_rows().into_iter().map(|(id, url, title)| {
            let on = Some(id) == active;
            let label = if !title.trim().is_empty() { title } else if url.is_empty() || url == "about:blank" { tr("browser_tab_blank") } else { url };
            let marked = !on && self.agent_mark == Some(id);
            div().id(("browser-tab", id as usize)).flex().flex_1().min_w(px(72.)).max_w(px(200.)).h(px(28.)).items_center().gap(px(6.))
                .pl(px(8.)).pr(px(2.)).rounded_t(px(6.)).cursor_pointer().role(Role::Tab).aria_selected(on).aria_label(label.clone())
                .when(on, |el| el.bg(theme::background()).border_1().border_b_0().border_color(theme::border()))
                .when(!on, |el| el.hover(|s| s.bg(theme::hover())))
                .child(chrome::small_icon(IconName::Globe, 12., theme::muted()).flex_shrink_0())
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(if on { theme::text() } else { theme::muted() }).child(label))
                .when(marked, |el| el.child(div().id(("browser-tab-agent", id as usize)).flex_shrink_0()
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("browser_tab_agent")).build(window, cx))
                    .child(chrome::small_icon(IconName::Bot, 12., theme::accent()))))
                .child(chrome::icon_button(("browser-tab-close", id as usize), IconName::Close, tr("browser_tab_close"), cx).w(px(20.)).h(px(20.))
                    .on_click(cx.listener(move |this, _, window, cx| { cx.stop_propagation(); this.close_tab(id, window, cx); })))
                .on_click(cx.listener(move |this, _, window, cx| { this.switch_tab(id, window, cx); }))
        }).collect::<Vec<_>>();
        let full = tabs.len() >= MAX_TABS;
        self.maybe_anchor(div().flex_shrink_0(), crate::tour::anchors::BROWSER_TABS)
            // Com o painel estreito as abas param na largura mínima e a faixa rola na horizontal, como a do terminal.
            .child(div().id("browser-tabs").w_full().min_w_0().flex().items_end().gap(px(2.)).px_2().pt(px(4.)).overflow_x_scroll()
                .border_b_1().border_color(theme::border())
                .role(Role::TabList).aria_label(tr("browser_tabs"))
                .children(tabs)
                .child(chrome::icon_button("browser-tab-new", IconName::Plus, tr("browser_tab_new"), cx).disabled(full).mb(px(1.)).flex_shrink_0()
                    .on_click(cx.listener(|this, _, window, cx| this.new_tab_by_person(window, cx)))))
            .into_any_element()
    }

    /// Botão de downloads da barra: anel enquanto baixa, ponto verde com download concluído ainda não visto.
    #[cfg(not(target_os = "macos"))]
    fn downloads_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.downloads.iter().any(|d| d.item.state == model::DownloadState::InProgress);
        self.maybe_anchor(div().flex_shrink_0().relative(), crate::tour::anchors::BROWSER_DOWNLOADS)
            .child(chrome::icon_button("browser-downloads", IconName::Download, tr("browser_downloads"), cx).selected(self.downloads_open)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.downloads_open = !this.downloads_open;
                    if this.downloads_open { this.downloads_unseen = false; }
                    cx.notify();
                })))
            .when(busy, |el| el.child(div().absolute().top(px(2.)).right(px(2.))
                .child(chrome::Spinner::new("browser-downloads-busy", IconName::LoaderCircle, px(9.), theme::accent()))))
            .when(!busy && self.downloads_unseen, |el| el.child(div().absolute().top(px(5.)).right(px(5.)).size(px(6.)).rounded_full().bg(theme::success())))
            .into_any_element()
    }

    /// "Downloads desta sessão", abaixo da barra: no Windows a página é janela própria e cobriria uma caixa solta.
    #[cfg(not(target_os = "macos"))]
    fn render_downloads(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use model::DownloadState;
        if !self.downloads_open { return None; }
        let now = super::side::now_seconds();
        let rows = self.downloads.iter().rev().enumerate().map(|(i, d)| {
            let item = &d.item;
            let size = size_text(item.total.unwrap_or(item.received).max(item.received));
            let (icon, color, sub) = match &item.state {
                DownloadState::Failed { reason } => (IconName::CircleX, theme::danger(), tr("browser_downloads_failed").replace("{reason}", reason)),
                DownloadState::Canceled => (IconName::CircleX, theme::muted(), tr("browser_downloads_canceled")),
                DownloadState::InProgress => (IconName::Download, theme::accent(), format!("{size} · {}", download_host(&item.url))),
                DownloadState::Completed { .. } => (IconName::File, theme::muted(), format!("{size} · {} · {}", download_host(&item.url), super::side::ago(now - d.at))),
            };
            let failed = matches!(item.state, DownloadState::Failed { .. });
            let busy = (item.state == DownloadState::InProgress).then(|| item.guid.clone());
            let done = match &item.state { DownloadState::Completed { path } => Some(path.clone()), _ => None };
            div().id(("browser-download", i)).flex().items_center().gap_2().px_3().py(px(5.)).rounded(px(6.))
                .when(done.is_some(), |el| el.cursor_pointer().hover(|s| s.bg(theme::hover())))
                .child(chrome::small_icon(icon, 16., color).flex_shrink_0())
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(12.)).child(item.file.clone()))
                    .child(div().truncate().text_size(px(11.)).text_color(if failed { theme::danger() } else { theme::muted() }).child(sub)))
                .when_some(done.clone(), |el, path| el.child(chrome::icon_button(("browser-download-reveal", i), IconName::FolderOpen, tr("file_card_show_in_folder"), cx)
                    .on_click(move |_, _, cx| { cx.stop_propagation(); cx.reveal_path(&path); })))
                .when_some(done, |el, path| el.on_click(cx.listener(move |this, _, window, cx| this.open_download(path.clone(), window, cx))))
                // Cada um em andamento tem o seu Cancelar: a linha de baixo da barra só mostra o mais recente.
                .when_some(busy, |el, guid| el.child(chrome::icon_button(("browser-download-cancel-row", i), IconName::Close, tr("browser_downloads_cancel"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.cancel_download(&guid, cx); }))))
        }).collect::<Vec<_>>();
        let empty = rows.is_empty();
        Some(div().id("browser-downloads-list").flex_shrink_0().flex().flex_col().border_b_1().border_color(theme::border())
            .child(div().flex().items_center().gap_2().px_3().py(px(4.))
                .child(div().flex_1().text_size(px(11.)).text_color(theme::muted()).child(tr("browser_downloads")))
                .child(Button::new("browser-downloads-folder").ghost().xsmall().icon(IconName::FolderOpen).label(tr("browser_downloads_open_folder"))
                    .on_click(|_, _, cx| cx.open_with_system(&crate::browser::downloads::downloads_dir())))
                .child(chrome::icon_button("browser-downloads-close", IconName::Close, tr("close"), cx)
                    .on_click(cx.listener(|this, _, _, cx| { this.downloads_open = false; cx.notify(); }))))
            .when(empty, |el| el.child(div().px_3().pb(px(8.)).text_size(px(12.)).text_color(theme::faint()).child(tr("browser_downloads_empty"))))
            .child(div().id("browser-downloads-rows").max_h(px(220.)).overflow_y_scroll().px_1().pb(px(4.)).flex().flex_col().children(rows))
            .into_any_element())
    }

    /// Linha do download mais recente, abaixo da barra: andamento com Cancelar; concluído com Abrir e Mostrar na pasta.
    #[cfg(not(target_os = "macos"))]
    fn render_download_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use model::DownloadState;
        let (guid, _, _) = self.download_line.as_ref()?;
        let item = &self.downloads.iter().find(|d| &d.item.guid == guid)?.item;
        let row = div().id("browser-download-line").flex_shrink_0().flex().items_center().gap_2().px_3().py(px(5.))
            .border_b_1().border_color(theme::border()).role(Role::Status).text_size(px(12.));
        let name = div().flex_1().min_w_0().truncate().child(item.file.clone());
        let close = chrome::icon_button("browser-download-line-close", IconName::Close, tr("close"), cx)
            .on_click(cx.listener(|this, _, _, cx| { this.download_line = None; cx.notify(); }));
        Some(match &item.state {
            DownloadState::InProgress => {
                let share = crate::api::download::share(item.received, item.total);
                let amount = match (share, item.total) {
                    (Some(share), Some(total)) => tr("browser_downloads_downloading")
                        .replace("{pct}", &((share * 100.).round() as u32).to_string()).replace("{size}", &size_text(total)),
                    _ => size_text(item.received),
                };
                let guid = item.guid.clone();
                row.child(chrome::small_icon(IconName::Download, 14., theme::muted()).flex_shrink_0()).child(name)
                    .when_some(share, |el, share| el.child(div().w(px(90.)).h(px(4.)).flex_shrink_0().rounded_full().bg(theme::border())
                        .child(div().h_full().rounded_full().bg(theme::accent()).w(relative(share)))))
                    .child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::muted()).child(amount))
                    .child(Button::new("browser-download-cancel").outline().xsmall().icon(IconName::Close).label(tr("browser_downloads_cancel"))
                        .on_click(cx.listener(move |this, _, _, cx| this.cancel_download(&guid, cx))))
            }
            DownloadState::Completed { path } => {
                let size = size_text(item.total.unwrap_or(item.received).max(item.received));
                let (open, reveal) = (path.clone(), path.clone());
                row.child(chrome::small_icon(IconName::Download, 14., theme::success()).flex_shrink_0())
                    .child(div().flex_1().min_w_0().flex().gap_1().overflow_hidden()
                        .child(div().min_w_0().truncate().child(item.file.clone()))
                        .child(div().flex_shrink_0().text_color(theme::muted()).child(tr("browser_downloads_done").replace("{size}", &size))))
                    .child(Button::new("browser-download-open").primary().xsmall().icon(IconName::File).label(tr("browser_downloads_open"))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_download(open.clone(), window, cx))))
                    .child(Button::new("browser-download-reveal").outline().xsmall().icon(IconName::FolderOpen).label(tr("file_card_show_in_folder"))
                        .on_click(move |_, _, cx| cx.reveal_path(&reveal)))
                    .child(close)
            }
            DownloadState::Failed { reason } => row.child(chrome::small_icon(IconName::CircleX, 14., theme::danger()).flex_shrink_0()).child(name)
                .child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::danger()).child(tr("browser_downloads_failed").replace("{reason}", reason)))
                .child(close),
            DownloadState::Canceled => return None,
        }.into_any_element())
    }

    #[cfg(target_os = "macos")]
    fn render_downloads(&self, _: &mut Context<Self>) -> Option<AnyElement> { None }

    #[cfg(target_os = "macos")]
    fn render_download_line(&self, _: &mut Context<Self>) -> Option<AnyElement> { None }

    /// O diálogo da página no painel: a pessoa responde aqui, ou o agente pelo verbo `dialog`.
    fn render_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // No Windows o diálogo é o nativo do WebView2, na frente da página: a pessoa responde nele.
        if cfg!(target_os = "windows") { return None; }
        let d = self.page.dialog.as_ref()?;
        let answer = |accept: bool| cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            let text = (accept && this.page.dialog.as_ref().is_some_and(|d| d.kind == "prompt")).then(|| this.dialog_input.read(cx).value().to_string());
            let Some(call) = this.engine().map(|e| e.answer_dialog(accept, text.as_deref())) else { return };
            cx.spawn(async move |this, cx| if let Err(e) = call.await {
                let _ = this.update(cx, |this, cx| { this.local_notice = Some(tr("browser_dialog_failed").replace("{e}", &e)); cx.notify(); });
            }).detach();
        });
        let title = tr(if d.kind == "alert" { "browser_dialog_says" } else { "browser_dialog_asks" });
        Some(div().id("browser-dialog").flex_shrink_0().flex().flex_col().gap_2().px_3().py(px(8.)).role(Role::AlertDialog)
            .bg(theme::warning().opacity(0.12)).border_b_1().border_color(theme::warning().opacity(0.4))
            .child(div().text_size(px(11.)).text_color(theme::muted()).child(title))
            .child(div().text_size(px(13.)).whitespace_normal().child(d.message.clone()))
            .when(d.kind == "prompt", |el| el.child(Input::new(&self.dialog_input).id("browser-dialog-input").small()))
            .child(div().flex().justify_end().gap_2()
                .when(d.kind != "alert", |el| el.child(Button::new("browser-dialog-cancel").outline().small().label(tr("browser_dialog_cancel")).on_click(answer(false))))
                .child(Button::new("browser-dialog-ok").primary().small().label(tr("browser_dialog_ok")).on_click(answer(true))))
            .into_any_element())
    }

    fn render_errors(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.errors_open || self.error_count == 0 { return None; }
        let lines = self.page_errors.iter().rev().cloned().collect::<Vec<_>>();
        Some(div().id("browser-errors").flex_shrink_0().flex().flex_col().border_b_1().border_color(theme::border())
            .child(div().flex().items_center().gap_2().px_3().py(px(4.))
                .child(div().flex_1().text_size(px(11.)).text_color(theme::muted()).child(tr("browser_errors_title")))
                .child(Button::new("browser-errors-clear").ghost().xsmall().label(tr("browser_errors_clear"))
                    .on_click(cx.listener(|this, _, _, cx| { (this.page_errors, this.error_count, this.errors_open) = (Default::default(), 0, false); cx.notify(); })))
                .child(chrome::icon_button("browser-errors-close", IconName::Close, tr("close"), cx)
                    .on_click(cx.listener(|this, _, _, cx| { this.errors_open = false; cx.notify(); }))))
            .child(div().id("browser-errors-list").max_h(px(160.)).overflow_y_scroll().px_3().pb(px(6.)).flex().flex_col().gap(px(3.))
                .children(lines.into_iter().map(|line| div().text_size(px(11.)).font_family("monospace").text_color(theme::danger())
                    .whitespace_normal().child(line))))
            .into_any_element())
    }

    fn copy_address(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        let Some(url) = url else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        self.copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
            let _ = this.update(cx, |this, cx| { this.copied = false; cx.notify(); });
        }).detach();
    }

    fn restore_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.page.url.clone().unwrap_or_default();
        self.address.update(cx, |input, cx| input.set_value(url, window, cx));
        self.invalid = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Site da página aberta (http/https), sem o `www.`: o que o diálogo oferece.
    #[cfg(not(target_os = "macos"))]
    fn page_site(&self) -> Option<String> { site_of(&self.page) }

    /// Diálogo "Usar meu login do Chrome em <site>": o perfil do navegador embutido é um só para todas as sessões e
    /// agentes, então a pessoa escolhe o alcance antes de qualquer cookie sair do Chrome.
    #[cfg(not(target_os = "macos"))]
    fn ask_chrome_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let site = self.page_site();
        let all = Rc::new(Cell::new(site.is_none()));
        let (title, help) = match &site {
            Some(site) => (tr("browser_login_title_site").replace("{site}", site), tr("browser_login_help_site").replace("{site}", site)),
            None => (tr("browser_login_title_all"), tr("browser_login_help_all")),
        };
        let check = site.is_some().then(|| (tr("browser_login_all_sites"), all.clone()));
        let panel = cx.entity().downgrade();
        chrome::confirm_alert_with(window, cx, title, help, check, tr("browser_login_ok"), ButtonVariant::Primary, move |window, cx| {
            let site = if all.get() { None } else { site.clone() };
            panel.update(cx, |this, cx| {
                this.import_site = site;
                this.login_hint = None;
                this.import_chrome_login(window, cx);
            }).is_ok()
        });
    }

    /// Página https com campo de senha visível: sugere trazer o login, uma vez por site. Só a linha; importar continua
    /// dependendo do diálogo.
    #[cfg(not(target_os = "macos"))]
    fn maybe_suggest_login(&mut self, cx: &mut Context<Self>) {
        if self.page.loading || Self::auto_login_enabled() { return; }
        let Some(site) = self.page_site() else { return };
        if self.login_hint.as_ref().is_some_and(|hint| *hint != site) { self.login_hint = None; }
        if self.hint_checked.as_deref() == Some(site.as_str()) || !self.page.url.as_deref().is_some_and(|u| u.starts_with("https:")) {
            return;
        }
        let Some(cdp) = self.cdp.clone() else { return };
        self.hint_checked = Some(site.clone());
        let js = "(() => { const vis = (el) => el.offsetParent !== null && !el.disabled;             const walk = (root) => [...root.querySelectorAll('*')].some((el) => (el.tagName === 'INPUT' && el.type === 'password' && vis(el)) || (el.shadowRoot && walk(el.shadowRoot)));             return walk(document); })()";
        let params = serde_json::json!({"expression": js, "returnByValue": true});
        cx.spawn(async move |this, cx| {
            // SPA desenha o formulário depois do carregamento.
            for wait in [0u64, 1500, 4000] {
                if wait > 0 { cx.background_executor().timer(std::time::Duration::from_millis(wait)).await; }
                if !this.read_with(cx, |this, _| this.page_site().as_deref() == Some(site.as_str())).unwrap_or(false) { return; }
                if cdp.call("Runtime.evaluate", params.clone()).await.is_ok_and(|v| v["result"]["value"].as_bool() == Some(true)) {
                    let _ = this.update(cx, |this, cx| { this.login_hint = Some(site.clone()); cx.notify(); });
                    return;
                }
            }
        }).detach();
    }

    #[cfg(not(target_os = "macos"))]
    fn auto_login_enabled() -> bool {
        crate::appearance::get().auto_browser_login
    }

    /// Pedido do agente: só a linha desenhada pelo app aprova. Clique do agente cai na página (pela depuração) e o
    /// celular só vê a página, então nenhum dos dois alcança esta linha. Com `auto_browser_login` ligado no Beta,
    /// aprova direto sem mostrar a faixa de confirmação.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn request_login(&mut self, site: Option<String>, reply: futures::channel::oneshot::Sender<crate::browser::control::Reply>,
        cx: &mut Context<Self>) {
        let site = site.or_else(|| self.page_site());
        if Self::auto_login_enabled() {
            if let Some(cdp) = self.cdp.clone() {
                if let Some((_, old)) = self.login_reply.replace((site.clone(), reply)) {
                    let _ = old.send(crate::browser::control::Reply::Error("login_not_finished", "erro: outro pedido de login foi aprovado no lugar".into()));
                }
                // O pedido antigo (esperando outra aba nascer ou com leitura em curso) saiu junto com a resposta dele.
                self.import_pending = false;
                self.import_tab = None;
                self.import_seq += 1;
                self.importing = false;
                self.import_site = site;
                self.login_hint = None;
                self.import_chrome_login_with(cdp, cx);
                return;
            }
            if self.starting.is_some() {
                if let Some((_, old)) = self.login_reply.replace((site.clone(), reply)) {
                    let _ = old.send(crate::browser::control::Reply::Error("login_not_finished", "erro: outro pedido de login foi aprovado no lugar".into()));
                }
                self.import_site = site;
                self.login_hint = None;
                self.import_seq += 1;
                self.importing = false;
                self.import_pending = true;
                self.import_tab = self.tabs.active();
                self.cookies_status = Some(tr("browser_cookies_starting"));
                cx.notify();
                return;
            }
        }
        if let Some((_, old)) = self.login_request.replace((site, reply)) {
            let _ = old.send(crate::browser::control::Reply::Error("login_not_finished", "erro: outro pedido de login substituiu este".into()));
        }
        cx.notify();
    }

    /// Resposta ao agente: a contagem ou o motivo, nunca valor de cookie.
    #[cfg(not(target_os = "macos"))]
    /// `Ok((trazidos, de fora))`.
    fn finish_login(&mut self, result: Result<(usize, usize), String>) {
        let Some((site, reply)) = self.login_reply.take() else { return };
        let site = site.unwrap_or_else(|| "todos os sites".into());
        let skipped = |n: usize| if n > 0 { format!(" ({n} ficaram de fora)") } else { String::new() };
        use crate::browser::control::Reply;
        let reply_text = match result {
            Ok((0, out)) => Reply::Error("login_not_finished", format!("erro: login de {site} nao veio: nenhum cookie do site no navegador{}", skipped(out))),
            Ok((n, out)) => Reply::Text(format!("ok: {n} cookies para {site}{}", skipped(out))),
            Err(e) => Reply::Error("login_not_finished", format!("erro: login de {site} nao veio: {e}")),
        };
        let _ = reply.send(reply_text);
    }

    #[cfg(not(target_os = "macos"))]
    fn answer_login_request(&mut self, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((site, reply)) = self.login_request.take() else { return };
        // O agente desistiu (passou o prazo do verbo): aprovar agora traria cookies para ninguém.
        if reply.is_canceled() {
            self.cookies_status = Some(tr("browser_login_agent_expired"));
            cx.notify();
            return;
        }
        if !allow {
            let _ = reply.send(crate::browser::control::Reply::Error("login_not_approved", "erro: login recusado pelo usuario".into()));
            cx.notify();
            return;
        }
        if let Some((_, old)) = self.login_reply.replace((site.clone(), reply)) {
            let _ = old.send(crate::browser::control::Reply::Error("login_not_finished", "erro: outro pedido de login foi aprovado no lugar".into()));
        }
        // A leitura em curso de um pedido anterior não responde a este.
        self.import_seq += 1;
        self.importing = false;
        self.import_site = site;
        self.login_hint = None;
        self.import_chrome_login(window, cx);
    }

    /// Traz o login do navegador real do usuário para o navegador embutido, só no clique: no Linux pelo perfil em
    /// disco; senão pela depuração, onde cada conexão faz o Chrome perguntar "Permitir a depuração remota?".
    #[cfg(not(target_os = "macos"))]
    fn import_chrome_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cdp) = self.cdp.clone() else {
            // Sem página aberta o motor nem existe: o botão o faz nascer e a importação segue quando ele estiver pronto.
            self.import_pending = true;
            self.cookies_status = Some(tr("browser_cookies_starting"));
            // `go` refaz o motor que falhou ou caiu.
            if self.starting.is_none() { self.go("about:blank".into(), By::User, window, cx); }
            self.import_tab = self.tabs.active();
            cx.notify();
            return;
        };
        self.import_chrome_login_with(cdp, cx);
    }

    #[cfg(not(target_os = "macos"))]
    fn import_chrome_login_with(&mut self, cdp: Rc<crate::browser::cdp::Cdp>, cx: &mut Context<Self>) {
        use crate::browser::chrome_import;
        // No Linux o perfil em disco vem primeiro: sem diálogo no navegador da pessoa, e com ele fechado.
        #[cfg(target_os = "linux")]
        {
            let mut sources = chrome_import::disk::sources();
            // Quando o agente pediu `login` com o Ardia Beta ligado, prefere o Ardia antes de qualquer escolha antiga.
            if self.login_reply.is_some() && crate::appearance::get().ardia_browser {
                let ardia_pos: Vec<usize> = sources.iter().enumerate()
                    .filter(|(_, s)| s.label.starts_with("Ardia"))
                    .map(|(i, _)| i)
                    .collect();
                if ardia_pos.len() == 1 {
                    let chosen = sources.remove(ardia_pos[0]);
                    self.read_disk_cookies(chosen, cx);
                    return;
                }
            }
            // Perfil salvo de uma escolha anterior (identidade pelo caminho do banco; rótulo legado só se for único).
            if let Some(saved) = crate::appearance::cookie_source() {
                let matched = sources.iter().position(|s| s.id() == saved).or_else(|| {
                    let by_label: Vec<usize> = sources.iter().enumerate()
                        .filter(|(_, s)| s.label == saved)
                        .map(|(i, _)| i)
                        .collect();
                    match by_label.as_slice() {
                        [only] => Some(*only),
                        _ => None,
                    }
                });
                if let Some(pos) = matched {
                    let chosen = sources.remove(pos);
                    self.read_disk_cookies(chosen, cx);
                    return;
                }
            }
            if sources.len() == 1 || (self.login_reply.is_some() && Self::auto_login_enabled() && !sources.is_empty()) {
                self.read_disk_cookies(sources.remove(0), cx);
                return;
            }
            if !sources.is_empty() {
                self.cookie_sources = sources;
                self.cookies_status = Some(tr("browser_cookies_pick"));
                cx.notify();
                return;
            }
        }
        self.cookies_status = Some(tr("browser_cookies_fetching"));
        cx.notify();
        // Plano B pra Chromium/Brave antigos: porta fixa por variável de ambiente.
        let port = std::env::var("HANGAR_CHROME_CDP_PORT").ok().and_then(|v| v.trim().parse().ok());
        self.importing = true;
        self.import_seq += 1;
        let seq = self.import_seq;
        let fetch = cx.background_executor().spawn(async move {
            chrome_import::fetch_cookies(port).map_err(|e| match e {
                chrome_import::ImportError::ChromeClosed => None,
                e => Some(tr(e.status_key()).replace("{e}", e.detail())),
            })
        });
        cx.spawn(async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| this.apply_cookies(result, cdp, seq, cx));
        }).detach();
    }

    /// Lê os cookies do perfil escolhido em thread de fundo (cópia do banco e `sqlite3`).
    #[cfg(target_os = "linux")]
    fn read_disk_cookies(&mut self, source: crate::browser::chrome_import::disk::Source, cx: &mut Context<Self>) {
        // Guarda a identidade estável do perfil escolhido (caminho do banco) para não perguntar toda vez.
        if !self.cookie_sources.is_empty() && !source.label.is_empty() {
            crate::appearance::remember_cookie_source(&source.id());
        }
        self.cookie_sources.clear();
        let Some(cdp) = self.cdp.clone() else {
            let reason = tr("browser_cookies_starting");
            self.finish_login(Err(reason.clone()));
            self.cookies_status = Some(reason);
            cx.notify();
            return;
        };
        self.cookies_status = Some(tr("browser_cookies_reading").replace("{source}", &source.label));
        cx.notify();
        self.importing = true;
        self.import_seq += 1;
        let seq = self.import_seq;
        let fetch = cx.background_executor().spawn(async move {
            crate::browser::chrome_import::disk::read(&source)
                .map_err(|e| Some(tr(e.status_key()).replace("{e}", e.detail())))
        });
        cx.spawn(async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| this.apply_cookies(result, cdp, seq, cx));
        }).detach();
    }

    /// `Err(None)` é o Chrome sem depuração ligada; `Err(Some)`, a frase do erro.
    #[cfg(not(target_os = "macos"))]
    fn apply_cookies(&mut self, result: Result<Vec<serde_json::Value>, Option<String>>,
        cdp: Rc<crate::browser::cdp::Cdp>, seq: u64, cx: &mut Context<Self>) {
        if self.import_seq != seq { return; }
        self.importing = false;
        let cookies = match result {
            Ok(cookies) => cookies,
            Err(None) => {
                // Sem depuração ligada, o clique já abre a página do toggle no Chrome — um passo, não dois.
                self.activate_chrome(cx);
                self.finish_login(Err("a depuracao remota do Chrome esta desligada; a instrucao para liga-la esta no painel".into()));
                return;
            }
            Err(Some(text)) => {
                self.finish_login(Err(text.clone()));
                self.cookies_status = Some(text);
                cx.notify();
                return;
            }
        };
        let mut cookies = match &self.import_site {
            Some(site) => crate::browser::chrome_import::for_site(cookies, site),
            None => cookies,
        };
        // Painel de sessão de outra máquina: toda aba dele roda no contexto de lá, cujo `localhost` é o de lá, e o
        // loopback daqui não vai para ele. Vale para o painel inteiro: a aba nos campos pode não ser a do `cdp`.
        #[cfg(target_os = "linux")]
        if self.proxy.is_some() || self.agent_proxy.is_some() {
            cookies.retain(|c| !crate::browser::is_loopback_cookie(c));
        }
        // Cookie do disco que a chave do chaveiro não abriu: conta por site, para o login que faltou não virar "nenhum cookie".
        let before = cookies.len();
        cookies.retain(|c| c.get("__locked").is_none());
        let locked = before - cookies.len();
        if cookies.is_empty() && locked > 0 {
            let reason = tr("browser_cookies_keyring");
            self.finish_login(Err(reason.clone()));
            self.cookies_status = Some(reason);
            cx.notify();
            return;
        }
        // 0 cookies não é sucesso: a pessoa vê "nenhum cookie", não "0 trazidos" parecendo que deu certo.
        if cookies.is_empty() {
            self.finish_login(Ok((0, locked)));
            self.cookies_status = Some(match &self.import_site {
                Some(site) => tr("browser_login_none_site").replace("{site}", site),
                None => tr("browser_cookies_none"),
            });
            cx.notify();
            return;
        }
        let site = self.import_site.clone();
        cx.spawn(async move |this, cx| {
            // `Network.setCookies` grava no BrowserContext da própria aba (local OU contexto isolado remoto);
            // `Storage.setCookies` numa sessão de página gravava sempre no perfil padrão e deixava a aba remota sem cookies.
            // O Chromium recusa o lote inteiro por um cookie inválido: aí vai um por um e só os recusados ficam de fora.
            let total = cookies.len();
            let reply = match cdp.call("Network.setCookies", serde_json::json!({"cookies": cookies})).await {
                Ok(_) => Ok(total),
                Err(e) => {
                    let mut written = 0;
                    for cookie in &cookies {
                        if cdp.call("Network.setCookies", serde_json::json!({"cookies": [cookie]})).await.is_ok() { written += 1; }
                    }
                    if written > 0 { Ok(written) } else { Err(e) }
                }
            };
            // Persiste no perfil principal em disco e espelha nos contextos remotos ativos (exceto loopback),
            // para os cookies trazidos não sumirem ao reiniciar o app nem ao trocar entre usuário e agente.
            #[cfg(target_os = "linux")]
            if reply.is_ok() {
                cdp.browser().mirror_cookies(&cookies).await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.import_seq != seq { return; }
                match reply {
                    Ok(count) => {
                        this.finish_login(Ok((count, total - count + locked)));
                        let mut done = match &site {
                            Some(site) => tr("browser_login_ok_site").replace("{site}", site),
                            None => tr("browser_cookies_ok"),
                        }.replace("{n}", &count.to_string());
                        let skipped = total - count + locked;
                        if skipped > 0 { done = format!("{done} {}", tr("browser_cookies_partial").replace("{n}", &skipped.to_string())); }
                        this.cookies_status = Some(done.clone());
                        // Recarrega a aba que recebeu os cookies, ativa ou escondida: a pessoa pode ter trocado de aba no meio.
                        let receiver = if this.cdp.as_ref().is_some_and(|c| Rc::ptr_eq(c, &cdp)) {
                            this.engine().cloned().map(|engine| (engine, this.page_site()))
                        } else {
                            this.tabs.list().find_map(|(_, slot)| {
                                let tab = slot.borrow();
                                let engine = tab.engine().filter(|_| tab.cdp.as_ref().is_some_and(|c| Rc::ptr_eq(c, &cdp)))?;
                                Some((engine, site_of(&tab.page)))
                            })
                        };
                        if let Some((engine, current)) = receiver {
                            // Se a página já tinha redirecionado para outro host (ex.: mail.google.com → accounts.google.com)
                            // e o login trouxe os cookies de `site`, volta direto para `https://<site>` em vez de recarregar
                            // a tela de login.
                            match (&site, current) {
                                (Some(target), Some(current)) if current != *target => engine.load(&format!("https://{target}")),
                                _ => engine.reload(),
                            }
                        }
                        // Sucesso é aviso, não estado: some sozinho. Erro fica até a próxima tentativa.
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(6)).await;
                            let _ = this.update(cx, |this, cx| {
                                if this.cookies_status.as_deref() == Some(done.as_str()) { this.cookies_status = None; cx.notify(); }
                            });
                        }).detach();
                    }
                    Err(e) => {
                        this.finish_login(Err(e.clone()));
                        this.cookies_status = Some(tr("browser_cookies_error").replace("{e}", &e));
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    /// Abre a página da depuração remota no navegador do usuário e copia o endereço: o navegador em execução recusa
    /// `chrome://` vindo da linha de comando, então a instrução manda colar na barra.
    #[cfg(not(target_os = "macos"))]
    fn activate_chrome(&mut self, cx: &mut Context<Self>) {
        self.cookies_status = Some(match crate::browser::chrome_import::open_remote_debug_page() {
            Some(browser) => {
                cx.write_to_clipboard(ClipboardItem::new_string(browser.page.to_owned()));
                format!("{} {}", tr("browser_cookies_chrome_off"), tr("browser_cookies_activate")).replace("{browser}", browser.name)
            }
            None => tr("browser_cookies_no_chrome"),
        });
        cx.notify();
    }

    /// Clique na GPUI com a página nativa segurando o foco do sistema: sem isto o teclado (Esc, atalhos) seguiria
    /// indo para a página.
    pub(super) fn release_focus(&self) {
        if let Some(engine) = self.engine() { engine.release_focus() }
    }

    pub(super) fn focus_address(&self, window: &mut Window, cx: &mut App) {
        self.address.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Diz se mudou. Escondida, a página não se posiciona no desenho e a janela nativa some.
    /// O controlador põe um viewport fixo na página escondida, para ela seguir desenhando para o hangar-preview.
    pub(super) fn set_shown(&mut self, shown: bool, covered: bool, cx: &mut Context<Self>) -> bool {
        if self.shown == shown { return false; }
        self.shown = shown;
        #[cfg(not(target_os = "macos"))]
        if !shown { self.stop_pick(cx); }
        #[cfg(target_os = "windows")]
        if shown && let Some(old) = self.still.take() { self.released.push(old); }
        #[cfg(target_os = "windows")]
        if !shown && covered && let Some(cdp) = self.cdp.clone() {
            // Coberta, a página só sai da frente com o último quadro pronto: sem ele o painel ficaria vazio atrás do
            // diálogo. O teto curto evita que um quadro que não vem segure a página por cima do diálogo.
            let shot = cdp.call("Page.captureScreenshot", serde_json::json!({"format": "jpeg", "quality": 85}));
            self.cover_gen += 1;
            let generation = self.cover_gen;
            cx.spawn(async move |this, cx| {
                let decode = |r: Result<serde_json::Value, String>| -> Option<Arc<Image>> {
                    use base64::Engine as _;
                    r.ok()?["data"].as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok())
                        .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)))
                };
                let put = |this: &mut Self, image: Option<Arc<Image>>| {
                    let Some(image) = image else { return };
                    if this.cover_gen != generation { return this.released.push(image); }
                    if let Some(old) = this.still.replace(image) { this.released.push(old); }
                };
                let leave = |this: &mut Self, cx: &mut Context<Self>| {
                    if let Some(engine) = this.engine() { engine.hide(); }
                    // Só agora o viewport fixo da página escondida: antes, a captura podia sair já nesse tamanho.
                    if let Some(ctl) = this.controller.clone() { cx.spawn(async move |_, _| ctl.set_hidden(true).await).detach(); }
                    cx.notify();
                };
                let timer = cx.background_executor().timer(std::time::Duration::from_millis(300));
                match futures::future::select(std::pin::pin!(shot), std::pin::pin!(timer)).await {
                    futures::future::Either::Left((r, _)) => {
                        let image = decode(r);
                        let _ = this.update(cx, |this, cx| if !this.shown { put(this, image); leave(this, cx); });
                    }
                    // Quadro lento: a página sai da frente agora, e o quadro entra quando chegar.
                    futures::future::Either::Right((_, shot)) => {
                        if this.update(cx, |this, cx| { if !this.shown { leave(this, cx); } !this.shown }).unwrap_or(false) {
                            let image = decode(shot.await);
                            let _ = this.update(cx, |this, cx| if !this.shown { put(this, image); cx.notify(); });
                        }
                    }
                }
            }).detach();
        } else if !shown && let Some(engine) = self.engine() { engine.hide(); }
        #[cfg(not(target_os = "windows"))]
        let _ = covered;
        #[cfg(target_os = "linux")]
        if shown && let Some(engine) = self.engine() { drop(engine.wake()); }
        #[cfg(not(target_os = "windows"))]
        if !shown && let Some(engine) = self.engine() { engine.hide(); }
        #[cfg(target_os = "windows")]
        let capturing = !shown && covered && self.cdp.is_some();
        #[cfg(not(target_os = "windows"))]
        let capturing = false;
        #[cfg(not(target_os = "macos"))]
        if !capturing && let Some(ctl) = self.controller.clone() { cx.spawn(async move |_, _| ctl.set_hidden(!shown).await).detach(); }
        #[cfg(not(target_os = "macos"))]
        if !shown { self.schedule_sleep(cx); }
        #[cfg(target_os = "macos")]
        let _ = cx;
        true
    }

    fn agent_paused(&self) -> bool {
        #[cfg(not(target_os = "macos"))]
        { self.paused.is_some() }
        #[cfg(target_os = "macos")]
        false
    }

    fn agent_acting(&self) -> bool {
        #[cfg(not(target_os = "macos"))]
        { self.agent.is_some() && self.paused.is_none() }
        #[cfg(target_os = "macos")]
        false
    }

    #[cfg(target_os = "linux")]
    fn probe_cursor(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) { let p = self.page_point(at); self.probe_again(p, cx); }

    /// `p` já em px da página.
    #[cfg(target_os = "linux")]
    fn probe_again(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        self.cursor_probe.1 = Some(p);
        if self.cursor_probe.0 { return; }
        let Some(cdp) = self.cdp.clone() else { return };
        self.cursor_probe.0 = true;
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        // O cursor e a área visível na mesma pergunta: zoom de SPA ou de pinça chega aqui sem esperar uma carga.
        let js = format!("(()=>({{cursor:{},view:{VIEWPORT}}}))()", cursor_at(x, y));
        let call = cdp.call("Runtime.evaluate", serde_json::json!({"expression": js, "returnByValue": true}));
        cx.spawn(async move |this, cx| {
            let value = call.await.ok().map(|r| r["result"]["value"].clone()).unwrap_or_default();
            let zoom = viewport_of(&value["view"]);
            let style = cursor_style(value["cursor"].as_str());
            let _ = this.update(cx, |this, cx| {
                this.cursor_probe.0 = false;
                if let Some(z) = zoom { this.page_zoom = z; }
                if this.cursor != style { this.cursor = style; cx.notify(); }
                // O mouse andou durante a pergunta: pergunta de novo pelo ponto novo.
                if this.cursor_probe.1 != Some(p) && let Some(at) = this.cursor_probe.1 { this.probe_again(at, cx); }
            });
        }).detach();
    }

    /// Alguém vai usar a página (verbo do agente, espectador): acorda a página estacionada e recomeça a contagem.
    /// Devolve se ela estava dormindo.
    #[cfg(target_os = "windows")]
    pub(super) fn touch(&self, cx: &mut Context<Self>) -> bool {
        let woke = self.engine().is_some_and(|engine| engine.wake());
        self.schedule_sleep(cx);
        woke
    }

    /// Alguém vai usar a página no Linux (verbo do agente, espectador, CDP): acorda se congelada e devolve a espera
    /// até o Chromium confirmar o retorno a `active`.
    #[cfg(target_os = "linux")]
    pub(super) fn touch(&self, cx: &mut Context<Self>) -> crate::browser::Wake {
        let wake = self.engine().map_or_else(crate::browser::Wake::ready, |engine| engine.wake());
        self.schedule_sleep(cx);
        wake
    }

    /// Escondida, sem verbo do agente, sem carga em voo e sem espectador por `SLEEP_AFTER`, descansa a página.
    #[cfg(not(target_os = "macos"))]
    fn schedule_sleep(&self, cx: &mut Context<Self>) {
        if self.shown { return; }
        let turn = self.idle.get() + 1;
        self.idle.set(turn);
        let timer = cx.background_executor().timer(SLEEP_AFTER);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |panel, cx| {
                if panel.idle.get() != turn || panel.shown { return; }
                // Um `wait` longo segura a vez do controlador; carga, popup, cliente CDP ou espectador impedem congelar.
                let busy = panel.controller.as_ref().is_some_and(|c| c.busy()) || panel.viewer.borrow().is_some();
                #[cfg(target_os = "linux")]
                let busy = busy || panel.agent_running > 0 || panel.cdp_clients.load(std::sync::atomic::Ordering::Acquire) > 0
                    || panel.page.loading || panel.page.dialog.is_some() || panel.importing || panel.popup.is_some();
                if busy { return panel.schedule_sleep(cx); }
                if let Some(engine) = panel.engine() { engine.sleep(); }
            });
        }).detach();
    }

    /// Ponto do painel em px da página.
    fn page_point(&self, at: Point<Pixels>) -> Point<Pixels> {
        #[cfg(target_os = "linux")]
        let (zoom, ox, oy) = if self.emulated.is_some() && self.page_zoom.0 > 0. { self.page_zoom } else { (1., 0., 0.) };
        #[cfg(not(target_os = "linux"))]
        let (zoom, ox, oy) = (1., 0., 0.);
        let (p, s) = (at - self.origin.get(), self.page_scale.get() / zoom);
        point(px(ox + f32::from(p.x) * s), px(oy + f32::from(p.y) * s))
    }

    /// Relido ao trocar de tela emulada e a cada página carregada, um quadro depois: o tamanho emulado chega à página
    /// depois da resposta do CDP. Sem emulação o zoom não entra na conta.
    #[cfg(target_os = "linux")]
    fn refresh_zoom(&mut self, cx: &mut Context<Self>) {
        if self.emulated.is_none() { self.page_zoom = (1., 0., 0.); return; }
        let Some(cdp) = self.cdp.clone() else { return };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            let call = cdp.call("Runtime.evaluate", serde_json::json!({"expression": format!("({VIEWPORT})"), "returnByValue": true}));
            let zoom = call.await.ok().and_then(|r| viewport_of(&r["result"]["value"]));
            let _ = this.update(cx, |this, _| if let Some(z) = zoom { this.page_zoom = z });
        }).detach();
    }

    fn pointer(&self, kind: Pointer, button: MouseButton, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        // Escolhendo elemento, só o esquerdo vai ao modo de inspeção, que o segura antes da página; o direito e o do
        // meio abririam menu e aba nela.
        #[cfg(not(target_os = "macos"))]
        if self.pick.on && kind != Pointer::Move && button != MouseButton::Left { return; }
        if let Some(engine) = self.engine() { engine.mouse(kind, button, self.page_point(at), clicks, modifiers); }
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let page = div().id("browser-page").relative().flex_1().min_h_0().overflow_hidden()
            .track_focus(&self.focus).key_context("BrowserPage");
        let note = |text: String, color: Hsla| div().size_full().flex().items_center().justify_center().p_4()
            .text_size(px(12.)).text_color(color).text_center().whitespace_normal().child(text);
        let failure = |text: String, cx: &mut Context<Self>| div().size_full().flex().flex_col().items_center().justify_center().gap_3().p_4()
            .child(div().text_size(px(12.)).text_color(theme::danger()).text_center().whitespace_normal().child(text))
            .child(Button::new("browser-retry").outline().small().icon(IconName::RotateCw).label(tr("browser_retry"))
                .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx))));
        let engine = match &self.engine {
            None if self.starting.is_some() => return page.role(Role::Status).child(note(tr("loading"), theme::muted())).into_any_element(),
            None => return page.child(note(tr("browser_empty"), theme::faint())).into_any_element(),
            Some(Err(error)) => return page.role(Role::Alert)
                .child(failure(tr("browser_failed").replace("{error}", error), cx)).into_any_element(),
            Some(Ok(engine)) => engine.clone(),
        };
        #[cfg(target_os = "linux")]
        let engine = self.popup.as_ref().map_or(engine, |p| p.engine.clone());
        // No Linux o erro da carga toma o lugar da página de erro do Chromium (em inglês e sem o botão). No Windows a
        // página é janela própria e ficaria por cima: lá o erro só vira página quando não há página nenhuma.
        if let Some(error) = &self.page.error && (cfg!(target_os = "linux") || self.page.url.is_none()) {
            return page.role(Role::Alert).child(failure(error.clone(), cx)).into_any_element();
        }
        let (origin, page_scale) = (self.origin.clone(), self.page_scale.clone());
        #[cfg(target_os = "linux")]
        let emulated = self.emulated;
        #[cfg(not(target_os = "linux"))]
        let emulated: Option<(f32, f32)> = None;
        #[cfg(target_os = "linux")]
        let (ctl, scale) = (self.controller.clone(), self.scale.clone());
        #[cfg(target_os = "linux")]
        let (hover, zoom) = (self.pick.hover.filter(|_| self.pick.on), if emulated.is_some() && self.page_zoom.0 > 0. { self.page_zoom } else { (1., 0., 0.) });
        let label = if self.page.title.trim().is_empty() { tr("browser") } else { self.page.title.clone() };
        #[cfg(target_os = "linux")]
        let page = page.cursor(self.cursor);
        #[cfg(target_os = "windows")]
        let page = page.when_some(self.still.clone().filter(|_| !self.shown), |el, still| el.child(img(still).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)));
        page.bg(theme::background()).aria_label(label)
            .when(self.shown, |el| el.child(canvas(|_, _, _| {}, move |bounds, _, window, _cx| {
                // Tela emulada: encaixada no painel, centrada no topo, e o ponteiro convertido na mesma escala.
                let placed = match emulated {
                    Some((w, h)) if w > 0. && h > 0. => {
                        let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        let s = (bw / w).min(bh / h);
                        page_scale.set(1. / s);
                        Bounds { origin: bounds.origin + point(px((bw - w * s) / 2.), px(0.)), size: size(px(w * s), px(h * s)) }
                    }
                    _ => { page_scale.set(1.); bounds }
                };
                origin.set(placed.origin);
                engine.place(placed, window);
                // Realce do modo de escolha por cima do quadro: o do Chromium não sai no `chrome-headless-shell`.
                #[cfg(target_os = "linux")]
                if let Some(rect) = hover {
                    let area = pick::hover_bounds(rect, placed, page_scale.get(), zoom);
                    window.paint_quad(quad(area, px(0.), theme::accent().opacity(0.18), px(2.), theme::accent(), BorderStyle::Solid));
                }
                // A página desenha na escala desta janela (o Chromium nasce em 1, às vezes com ela escondida).
                #[cfg(target_os = "linux")]
                if scale.replace(window.scale_factor()) != window.scale_factor() && let Some(ctl) = ctl.clone() {
                    let wanted = window.scale_factor();
                    window.spawn(_cx, async move |_| ctl.set_scale(wanted).await).detach();
                }
            }).absolute().inset_0()))
            // Só no Linux a GPUI desenha por cima da página; no Windows ela é janela própria e cobriria o contorno.
            .when(cfg!(target_os = "linux") && self.agent_acting(), |el| el.child(div().absolute().inset_0().border_2().border_color(theme::accent())))
            // Os três botões: o direito abre o menu da página, o do meio abre link em outra aba (que vira esta).
            .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if !matches!(event.button, MouseButton::Left | MouseButton::Right | MouseButton::Middle) { return; }
                #[cfg(not(target_os = "macos"))]
                this.user_input(cx);
                this.focus.focus(window, cx);
                #[cfg(target_os = "linux")]
                if event.button == MouseButton::Left { this.pick.shift = event.modifiers.shift; }
                this.pointer(Pointer::Down, event.button, event.position, event.click_count, &event.modifiers);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.button, event.position, event.click_count, &event.modifiers)))
            .on_mouse_up(MouseButton::Right, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.button, event.position, event.click_count, &event.modifiers)))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.button, event.position, event.click_count, &event.modifiers)))
            // Soltar fora da página ainda termina o arrasto começado nela.
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.button, event.position, event.click_count, &event.modifiers)))
            .on_mouse_up_out(MouseButton::Right, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.button, event.position, event.click_count, &event.modifiers)))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(|this, event: &MouseUpEvent, _, _| this.pointer(Pointer::Up, event.button, event.position, event.click_count, &event.modifiers)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _cx| {
                this.pointer(Pointer::Move, MouseButton::Left, event.position, 0, &event.modifiers);
                #[cfg(target_os = "linux")]
                this.probe_cursor(event.position, _cx);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, _| {
                // A caixa medida ficou para trás; a próxima medida vem com o mouse.
                #[cfg(target_os = "linux")]
                { this.pick.hover = None; }
                let Some(engine) = this.engine() else { return };
                // A GPUI manda 3 linhas por passo da roda; 17,78 px por linha dá os 53 px do Chrome no Linux.
                let delta = event.delta.pixel_delta(px(17.78));
                // A GPUI manda o sinal oposto ao do motor.
                engine.scroll(this.page_point(event.position), point(-delta.x, -delta.y), &event.modifiers);
            }))
            // A tecla é da página: os atalhos do app (Esc, "/") não comem o que se digita nela.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                #[cfg(not(target_os = "macos"))]
                this.user_input(cx);
                if let Some(engine) = this.engine() {
                    let k = &event.keystroke;
                    // O Chromium sem janela tem área de transferência própria: colar lê a do sistema e digita o texto.
                    let paste = (k.modifiers.control && !k.modifiers.alt && k.key == "v") || (k.modifiers.shift && k.key == "insert");
                    // E copiar escreve na do sistema. A leitura da seleção sai antes da tecla, que é entregue depois
                    // dela, na ordem: o Ctrl+X ainda não cortou o texto.
                    #[cfg(target_os = "linux")]
                    if (k.modifiers.control && !k.modifiers.alt && !k.modifiers.shift && matches!(k.key.as_str(), "c" | "x"))
                        || (k.modifiers.control && k.key == "insert") {
                        this.copy_selection(cx);
                    }
                    match paste.then(|| cx.read_from_clipboard().and_then(|item| item.text())).flatten() {
                        Some(text) => engine.insert_text(&text),
                        None => engine.key(true, k),
                    }
                }
                cx.stop_propagation();
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if let Some(engine) = this.engine() { engine.key(false, &event.keystroke); }
                cx.stop_propagation();
            }))
            .into_any_element()
    }
}

impl BrowserPanel {
    /// "Marcar antes" tira o print de antes da página aberta; marcado, vira "Comparar", que fecha o par e põe o cartão na
    /// conversa. Os dois ficam aqui porque a janela destacada mostra este mesmo painel.
    fn visual_mark_button(&self, ready: bool, cx: &mut Context<Self>) -> AnyElement {
        let before = self.visual_marked.is_none() || self.visual_marked != self.page.url;
        let (label, hint) = if before { ("visual_mark_before", "visual_mark_hint") } else { ("visual_compare_now", "visual_compare_hint") };
        let button = Button::new("browser-visual-mark").xsmall().flex_shrink_0()
            .icon(Icon::new(if before { IconName::Image } else { IconName::Check }).size(px(13.)))
            .label(tr_shared(label, &[])).tooltip(tr_shared(hint, &[]))
            .disabled(!ready || self.page.url.is_none() || self.visual_busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.visual_note = None;
                this.visual_busy = true;
                cx.emit(PanelEvent::VisualMark { key: this.key.clone(), before });
                cx.notify();
            }));
        let button = if before { button.ghost() } else { button.primary() };
        div().flex_shrink_0().flex().items_center().gap_1()
            .child(button)
            .children(self.visual_note.clone().map(|note| div().max_w(px(220.)).truncate().text_size(px(11.)).text_color(theme::warning()).child(note)))
            .into_any_element()
    }

    /// A resposta do servidor ao "Marcar antes" ou ao "Comparar".
    /// `lost`: o servidor não tem mais o antes (reiniciou, sessão renomeada); o botão volta a "Marcar antes".
    pub(super) fn visual_marked(&mut self, before: bool, result: Result<(), (String, bool)>, cx: &mut Context<Self>) {
        self.visual_busy = false;
        match result {
            Ok(()) => self.visual_marked = if before { self.page.url.clone() } else { None },
            Err((note, lost)) => {
                if lost { self.visual_marked = None; }
                self.visual_note = Some(note);
            }
        }
        cx.notify();
    }
}

impl Render for BrowserPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.engine().is_some();
        let back = chrome::icon_button("browser-back", IconName::ArrowLeft, tr("browser_back"), cx)
            .disabled(!ready || !self.page.can_back)
            .on_click(cx.listener(|this, _, _, _| if let Some(engine) = this.engine() { engine.back() }));
        let forward = chrome::icon_button("browser-forward", IconName::ArrowRight, tr("browser_forward"), cx)
            .disabled(!ready || !self.page.can_forward)
            .on_click(cx.listener(|this, _, _, _| if let Some(engine) = this.engine() { engine.forward() }));
        // Carregando, o mesmo lugar para a carga, como no Chrome.
        let reload = if self.page.loading && ready {
            chrome::icon_button("browser-stop", IconName::Close, tr("browser_stop"), cx)
                .on_click(cx.listener(|this, _, _, _| if let Some(engine) = this.engine() { engine.stop() }))
        } else {
            chrome::icon_button("browser-reload", IconName::RotateCw, tr("browser_reload"), cx)
                .disabled(!ready || self.page.url.is_none())
                .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx)))
        };
        let url = self.page.url.clone().filter(|u| u.starts_with("http://") || u.starts_with("https://"));
        let copy = chrome::icon_button("browser-copy", if self.copied { IconName::Check } else { IconName::Copy }, tr("browser_copy"), cx)
            .disabled(url.is_none())
            .on_click(cx.listener({ let url = url.clone(); move |this, _, _, cx| this.copy_address(url.clone(), cx) }));
        let ardia_on = crate::appearance::get().ardia_browser;
        let open_out_tip = if ardia_on { tr("browser_open_out_ardia") } else { tr("browser_open_out") };
        let open_out = chrome::icon_button("browser-open-out", IconName::ExternalLink, open_out_tip, cx)
            .disabled(url.is_none())
            .on_click(cx.listener({ let url = url.clone(); move |this, _, _, cx| if let Some(url) = &url { cx.emit(PanelEvent::OpenOut { key: this.key.clone(), url: url.clone() }); } }));
        let cowatch = ardia_on.then(|| {
            chrome::icon_button("browser-ardia-cowatch", IconName::Eye, tr("browser_ardia_cowatch"), cx)
                .on_click(cx.listener(move |this, _, _, cx| cx.emit(PanelEvent::ArdiaCowatch { key: this.key.clone(), url: url.clone() })))
        });
        let address = div().flex_1().min_w_0()
            .capture_action(cx.listener(|this, _: &Escape, window, cx| { cx.stop_propagation(); this.restore_address(window, cx); }))
            .child(Input::new(&self.address).id("browser-address").small().aria_label(tr("browser_address"))
                .when(self.page.loading, |el| el.suffix(chrome::Spinner::new("browser-loading", IconName::LoaderCircle, px(12.), theme::muted()))));
        let navigation = div().flex_grow(1.).flex_basis(px(410.)).min_w_0().flex().items_center().gap_1()
            .child(back).child(forward).child(reload).child(address)
            // O selo só aparece com erro: página limpa não ganha um zero na barra.
            .when(self.error_count > 0, |el| el.child(div().id("browser-errors-badge").flex_shrink_0().flex().items_center().gap_1()
                .px_2().py(px(2.)).rounded_full().cursor_pointer().bg(theme::danger().opacity(0.15)).border_1().border_color(theme::danger().opacity(0.4))
                .text_size(px(11.)).text_color(theme::danger()).role(Role::Button)
                .aria_label(tr("browser_errors_count").replace("{n}", &self.error_count.to_string()))
                .child(div().size(px(6.)).rounded_full().bg(theme::danger()))
                .child(if self.error_count == 1 { tr("browser_errors_one") } else { tr("browser_errors_count").replace("{n}", &self.error_count.to_string()) })
                .on_click(cx.listener(|this, _, _, cx| { this.errors_open = !this.errors_open; cx.notify(); }))));
        #[allow(unused_mut)]
        let mut tools = div().ml_auto().max_w_full().flex().flex_wrap().items_center().justify_end().gap_1()
            .child(copy).child(open_out).children(cowatch)
            .child(self.maybe_anchor(div().flex_shrink_0(), crate::tour::anchors::VISUAL_MARK).child(self.visual_mark_button(ready, cx)));
        #[cfg(target_os = "linux")]
        {
            let popout_btn = chrome::icon_button(
                "browser-popout",
                if self.detached { IconName::PanelRight } else { IconName::Maximize },
                tr(if self.detached { "browser_dock" } else { "browser_popout" }),
                cx,
            ).on_click(cx.listener(|this, _, _, cx| cx.emit(PanelEvent::TogglePopout { key: this.key.clone() })));
            tools = tools.child(self.maybe_anchor(div().flex_shrink_0(), crate::tour::anchors::BROWSER_POPOUT).child(popout_btn));
        }
        // Botão que traz o login do Chrome real do usuário (só onde o motor fala CDP).
        #[cfg(not(target_os = "macos"))]
        {
            tools = tools.child(chrome::icon_button("browser-shot", IconName::Image, tr("browser_send_shot"), cx)
                .disabled(!ready || self.page.url.is_none() || self.shooting)
                .on_click(cx.listener(|this, _, _, cx| this.send_shot(cx))));
            tools = tools.child(self.maybe_anchor(div().flex_shrink_0(), crate::tour::anchors::PICK_ELEMENT).child(self.pick_button(ready, cx)));
            tools = tools.child(self.downloads_button(cx));
            tools = tools.child(Button::new("browser-cookies")
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                    .hover(theme::hover()).active(theme::hover()))
                .icon(Icon::new(IconName::Key).size(px(14.))).label(tr("browser_cookies_bring"))
                .h(px(28.)).px(px(8.)).rounded(px(6.)).text_size(px(12.)).flex_shrink_0()
                .on_click(cx.listener(|this, _, window, cx| this.ask_chrome_login(window, cx))));
        }
        let toolbar = div().id("browser-toolbar").flex_shrink_0().flex().flex_wrap().items_center().gap_1().px_2().py(px(6.))
            .border_b_1().border_color(theme::border()).child(navigation).child(tools);
        // Com a página na tela, a falha dela fica numa linha; sem página, `render_page` a mostra no lugar dela.
        // A queda vence o endereço recusado: com a página branca, ela é o que explica a tela.
        let dead = self.engine().is_some_and(|e| !e.alive());
        let page_error = self.page.error.clone().filter(|_| !cfg!(target_os = "linux") && ready && self.page.url.is_some());
        let notice = if dead { page_error.clone() } else { self.invalid.clone().or(page_error) };
        #[allow(unused_mut)]
        let mut root = div().size_full().flex().flex_col().key_context("BrowserPanel")
            // Antes da página: atalhos de navegador valem no painel inteiro e não chegam a ela.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                let (m, page) = (k.modifiers, this.focus.is_focused(window));
                let only = |alt: bool| m.alt == alt && !m.control && !m.platform && !m.shift;
                match k.key.as_str() {
                    #[cfg(not(target_os = "macos"))]
                    "escape" if this.pick.on && !m.modified() => this.stop_pick(cx),
                    "l" if m.secondary(cx) && !m.alt && !m.shift => this.focus_address(window, cx),
                    "f5" if !m.modified() => this.retry(window, cx),
                    "r" if m.secondary(cx) && !m.alt && !m.shift => this.retry(window, cx),
                    // Abas: só com o foco dentro do painel; fora dele o Ctrl+W global segue fechando a sessão.
                    "t" if m.secondary(cx) && !m.alt && !m.shift => this.new_tab_by_person(window, cx),
                    "w" if m.secondary(cx) && !m.alt && !m.shift => this.close_active_tab(window, cx),
                    "tab" if m.control && !m.alt && !m.platform => this.cycle_tab(!m.shift, window, cx),
                    "left" if page && only(true) => { if let Some(engine) = this.engine() { engine.back() } }
                    "right" if page && only(true) => { if let Some(engine) = this.engine() { engine.forward() } }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(self.render_tabs(cx))
            .child(toolbar)
            .children(self.render_downloads(cx))
            .children(self.render_download_line(cx))
            .when_some(notice, |el, text| el.child(div().id("browser-notice").flex_shrink_0().flex().items_center().gap_2().px_3().py(px(6.)).role(Role::Alert)
                .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::danger()).whitespace_normal().child(text))
                .when(dead, |el| el.child(Button::new("browser-notice-retry").outline().xsmall().icon(IconName::RotateCw).label(tr("browser_retry"))
                    .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx)))))));
        #[cfg(not(target_os = "macos"))]
        {
            root = root.when_some(self.cookies_status.clone(), |el, text| el.child(div().id("browser-cookies-status")
                .flex_shrink_0().px_3().py(px(6.)).role(Role::Status)
                .text_size(px(11.)).text_color(theme::muted()).whitespace_normal().child(text)));
        }
        root = root.children(self.render_dialog(cx));
        root = root.children(self.render_errors(cx));
        let notice_line = |id: &'static str, text: String, cx: &mut Context<Self>, close: fn(&mut Self)| div().id(id).flex_shrink_0().flex()
            .items_center().gap_2().px_3().py(px(4.)).border_b_1().border_color(theme::border()).role(Role::Status)
            .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::warning()).whitespace_normal().child(text))
            .child(chrome::icon_button(SharedString::from(format!("{id}-close")), IconName::Close, tr("close"), cx)
                .on_click(cx.listener(move |this, _, _, cx| { close(this); cx.notify(); })));
        #[cfg(target_os = "linux")]
        if self.popup.is_some() {
            root = root.child(div().id("browser-popup").flex_shrink_0().flex().items_center().gap_2().px_3().py(px(4.))
                .border_b_1().border_color(theme::border()).role(Role::Status)
                .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::muted()).whitespace_normal().child(tr("browser_popup_open")))
                .child(Button::new("browser-popup-close").outline().xsmall().icon(IconName::Close).label(tr("browser_popup_close"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_popup(true, window, cx)))));
        }
        let page_notice = self.page.notice.clone().filter(|_| self.page.notice_seq != self.dismissed_notice);
        if let Some(text) = page_notice { root = root.child(notice_line("browser-page-notice", text, cx, |this| this.dismissed_notice = this.page.notice_seq)); }
        if let Some(text) = self.local_notice.clone() { root = root.child(notice_line("browser-local-notice", text, cx, |this| this.local_notice = None)); }
        #[cfg(not(target_os = "macos"))]
        { root = root.children(self.render_pick(cx)).children(self.render_agent(cx)); }
        #[cfg(not(target_os = "macos"))]
        if let Some((site, _)) = self.login_request.as_ref().filter(|(_, reply)| !reply.is_canceled()) {
            let text = match site {
                Some(site) => tr("browser_login_agent_site").replace("{site}", site),
                None => tr("browser_login_agent_all"),
            };
            root = root.child(div().id("browser-login-request").flex_shrink_0().flex().items_center().gap_2().px_3().py(px(6.))
                .border_b_1().border_color(theme::border()).role(Role::Alert)
                .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::text()).whitespace_normal().child(text))
                .child(Button::new("browser-login-deny").small().label(tr("browser_login_agent_deny"))
                    .on_click(cx.listener(|this, _, window, cx| this.answer_login_request(false, window, cx))))
                .child(Button::new("browser-login-allow").small().primary().label(tr("browser_login_agent_allow"))
                    .on_click(cx.listener(|this, _, window, cx| this.answer_login_request(true, window, cx)))));
        }
        #[cfg(not(target_os = "macos"))]
        if let Some(site) = self.login_hint.clone() {
            root = root.child(div().id("browser-login-hint").flex_shrink_0().flex().items_center().gap_2().px_3().py(px(6.))
                .border_b_1().border_color(theme::border()).role(Role::Status)
                .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(theme::muted()).whitespace_normal()
                    .child(tr("browser_login_hint").replace("{site}", &site)))
                .child(Button::new("browser-login-hint-use").small().label(tr("browser_login_hint_use"))
                    .on_click(cx.listener(|this, _, window, cx| this.ask_chrome_login(window, cx))))
                .child(chrome::icon_button("browser-login-hint-close", IconName::Close, tr("close"), cx)
                    .on_click(cx.listener(|this, _, _, cx| { this.login_hint = None; cx.notify(); }))));
        }
        #[cfg(target_os = "linux")]
        if !self.cookie_sources.is_empty() {
            let picks = self.cookie_sources.iter().enumerate().map(|(i, source)| {
                let source = source.clone();
                Button::new(("browser-cookie-source", i)).small().label(source.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.read_disk_cookies(source.clone(), cx)))
            });
            root = root.child(div().id("browser-cookie-sources").flex_shrink_0().flex().flex_wrap().gap_1().px_3().pb(px(6.))
                .children(picks));
        }
        root.child(self.render_page(cx))
    }
}

/// Zoom e deslocamento da área visível da página, no formato que `viewport_of` lê.
#[cfg(target_os = "linux")]
const VIEWPORT: &str = "[visualViewport.scale,visualViewport.offsetLeft,visualViewport.offsetTop]";

#[cfg(target_os = "linux")]
fn viewport_of(v: &serde_json::Value) -> Option<(f32, f32, f32)> {
    let n = |i: usize| v.get(i).and_then(serde_json::Value::as_f64).map(|x| x as f32);
    Some((n(0).filter(|z| *z > 0.)?, n(1)?, n(2)?))
}


/// Tamanho com a vírgula do português, como o resto do app (`312,0 KB`).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn size_text(bytes: u64) -> String { crate::api::download::size_label(bytes, crate::i18n::english()) }

/// Programa, script, atalho ou instalador, que o sistema executa ao abrir: abrir pede confirmação. Pelo nome (a base é
/// a lista de tipos perigosos do Chromium), e no Linux também pelo bit de execução.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn risky_file(path: &std::path::Path) -> bool {
    const RISKY: &[&str] = &[
        // Windows: executáveis, instaladores e pacotes.
        "exe", "com", "scr", "pif", "cpl", "msi", "msp", "mst", "msix", "msixbundle", "appx", "appxbundle", "application",
        "appref-ms", "gadget", "msc", "dll", "ocx", "sys", "inf", "reg", "diagcab",
        // Windows: scripts e o que os hospeda.
        "bat", "cmd", "ps1", "psm1", "psd1", "ps1xml", "psc1", "vb", "vbs", "vbe", "js", "jse", "ws", "wsf", "wsc", "wsh", "hta",
        "sct", "chm", "hlp",
        // Windows: atalhos que apontam para um programa.
        "lnk", "url", "scf", "xnk",
        // Java e multiplataforma.
        "jar", "jnlp",
        // Linux: scripts, pacotes e lançadores.
        "sh", "bash", "csh", "ksh", "zsh", "run", "appimage", "deb", "rpm", "desktop",
    ];
    let by_name = path.extension().and_then(|e| e.to_str()).is_some_and(|e| RISKY.contains(&e.to_ascii_lowercase().as_str()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) { return true; }
    }
    by_name
}

/// `hangar-preview tab list`: `{*| } {id}  {titulo||-}  {url}` por aba, como o Electron.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn tab_list(rows: &[(TabId, String, String)], active: Option<TabId>) -> String {
    rows.iter().map(|(id, url, title)| {
        let mark = if Some(*id) == active { '*' } else { ' ' };
        let title = if title.trim().is_empty() { "-" } else { title.as_str() };
        format!("{mark} {id}  {title}  {url}")
    }).collect::<Vec<_>>().join("\n")
}

/// Com mais de uma aba, o `shot` diz de qual aba é o print. O `url` fica sem sufixo: quem o lê (MCP, `hangar-preview`)
/// espera só o endereço em JSON.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn tab_suffix(verb: &str, count: usize, tab: Option<TabId>) -> Option<String> {
    (count > 1 && verb == "shot").then(|| format!(" (aba {} de {count})", tab.unwrap_or(1)))
}

/// Verbo `downloads`: `{estado} {caminho ou nome}  {tamanho}  {url sem query}` por download, do mais antigo ao mais novo.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn downloads_report(items: &[DownloadEntry]) -> String {
    use model::DownloadState;
    if items.is_empty() { return "nenhum download nesta sessao".into(); }
    items.iter().map(|d| {
        let size = |n: u64| crate::api::download::size_label(n, false);
        let (state, place) = match &d.item.state {
            DownloadState::InProgress => ("baixando".to_owned(), d.item.file.clone()),
            DownloadState::Completed { path } => ("concluido".to_owned(), path.display().to_string()),
            DownloadState::Canceled => ("cancelado".to_owned(), d.item.file.clone()),
            DownloadState::Failed { reason } => (format!("falhou ({reason})"), d.item.file.clone()),
        };
        let amount = match (&d.item.state, d.item.total) {
            (DownloadState::InProgress, Some(total)) => format!("{} de {}", size(d.item.received), size(total)),
            (_, total) => size(total.unwrap_or(d.item.received).max(d.item.received)),
        };
        // A query e o fragmento ficam de fora: link assinado e token não vão ao agente.
        format!("{state} {place}  {amount}  {}", crate::browser::control::without_query(&d.item.url))
    }).collect::<Vec<_>>().join("\n")
}

/// O site do download, com a porta quando há: o que a lista mostra ao lado do tamanho.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn download_host(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| Some(match u.port() {
        Some(port) => format!("{}:{port}", u.host_str()?),
        None => u.host_str()?.trim_start_matches("www.").to_owned(),
    })).unwrap_or_default()
}

/// Linha do registro do agente (sem acento, com o tipo na frente) como a pessoa lê na lista do selo.
fn error_text(line: &str) -> String {
    if let Some(rest) = line.strip_prefix("erro nao tratado: ") { return tr("browser_errors_uncaught").replace("{e}", rest); }
    ["error: ", "assert: "].iter().find_map(|p| line.strip_prefix(p)).unwrap_or(line).to_owned()
}

/// "nav-tela está usando o navegador · clicando em “Salvar”". Nome longo de alvo é cortado: a faixa tem uma linha.
#[cfg(not(target_os = "macos"))]
fn describe_activity(key: &str, a: &crate::browser::control::Activity) -> String {
    let session = key.rsplit("::").next().unwrap_or(key);
    let target = a.target.as_deref().map(|t| {
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.chars().count() > 40 { format!("{}…", t.chars().take(39).collect::<String>()) } else { t }
    });
    let (named, plain) = match a.verb.as_str() {
        "click" => ("browser_ctl_click", "browser_ctl_click_plain"),
        "fill" => ("browser_ctl_fill", "browser_ctl_fill_plain"),
        "hover" => ("browser_ctl_hover", "browser_ctl_hover_plain"),
        "press" => ("browser_ctl_press", "browser_ctl_type"),
        "type" => ("", "browser_ctl_type"),
        "snapshot" | "text" | "form" | "query" | "url" | "console" | "network" => ("", "browser_ctl_read"),
        "wait" => ("", "browser_ctl_wait"),
        "shot" => ("", "browser_ctl_shot"),
        _ => ("", ""),
    };
    let using = tr("browser_ctl_using").replace("{session}", session);
    let doing = match target {
        Some(t) if !named.is_empty() => tr(named).replace("{target}", &t),
        _ if !plain.is_empty() => tr(plain),
        _ => return using,
    };
    format!("{using} · {doing}")
}

impl Hangar {
    /// Linha Navegador do menu do painel: abre o navegador na primeira vez e leva à aba dele.
    pub(super) fn open_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_is_remote() {
            match self.pin_place() {
                // O navegador roda neste app: monta o painel com barra de endereço normalmente para o dono navegar.
                Some(super::browser_use_view::Place::Here) => {}
                Some(super::browser_use_view::Place::Other) => {
                    self.show_browser_tab(window, cx);
                    return;
                }
                Some(super::browser_use_view::Place::Session) | None => {
                    if self.remote_browser_for(window, cx).is_some() {
                        self.show_browser_tab(window, cx);
                        return;
                    }
                    // Sem app desktop remoto na máquina da sessão: abre o painel aqui para o dono poder digitar URLs.
                }
            }
        }
        let Some(key) = self.browser_key() else { return };
        #[cfg(target_os = "linux")]
        { self.side.warm = Engine::warm(window, cx).inspect_err(|e| eprintln!("[nav] Chromium nao subiu antes do endereco: {e}")).ok(); }
        let browser = self.browser_for(key, window, cx);
        self.show_browser_tab(window, cx);
        update_browser_in_window(&browser, window, cx, |panel, window, cx| panel.focus_address(window, cx));
    }

    /// "Abrir no painel" do site da conversa: o mesmo endereço no navegador desta sessão, à frente.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn open_in_browser_panel(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        // Sem sessão com painel o link não se perde: vai ao navegador do sistema.
        let Some(key) = self.browser_key() else { return cx.open_url(&url) };
        let browser = self.browser_for(key, window, cx);
        update_browser_in_window(&browser, window, cx, |panel, window, cx| panel.go(url, By::User, window, cx));
        self.show_browser_tab(window, cx);
    }

    /// HTML citado aberto como página isolada (`file/page`) no navegador da sessão `session`. Se a pessoa já trocou de
    /// sessão quando a resposta chegou, a página fica na aba Navegador da sessão dela, sem roubar a tela.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn open_page_for(&mut self, session: &SessionKey, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = format!("{}::{}", super::servers::norm(&session.server), session.name);
        let shown = self.browser_key().as_deref() == Some(key.as_str());
        let browser = self.browser_for(key.clone(), window, cx);
        update_browser_in_window(&browser, window, cx, |panel, window, cx| panel.go(url, By::User, window, cx));
        if shown { self.show_browser_tab(window, cx); } else {
            self.side.browser_open.insert(key.clone());
            self.side.tabs.insert(key, SideTab::Browser);
        }
    }

    /// Painel aberto com a aba Navegador da sessão aberta à frente.
    pub(super) fn show_browser_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.side_key() else { return };
        if !self.side.open { self.toggle_side(cx); }
        self.side.browser_open.insert(key);
        self.choose_side_tab(SideTab::Browser, window, cx);
    }

    /// O × da aba Navegador: a aba sai desta sessão e a página se esconde, mas o motor fica para o "+" reabrir a mesma
    /// página.
    pub(super) fn close_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let showing = self.side_tab() == SideTab::Browser;
        if let Some(key) = self.side_key() {
            self.side.browser_open.remove(&key);
            self.dock_all_for_key(&key, window, cx);
        }
        #[cfg(target_os = "linux")]
        { self.side.warm = None; }
        for (key, browser) in self.side.browsers.iter().map(|(k, b)| (k.clone(), b.clone())).collect::<Vec<_>>() {
            if !self.is_local_browser_detached(&key, browser.entity_id()) {
                browser.update(cx, |panel, cx| { panel.set_shown(false, false, cx); });
            }
        }
        if showing { self.choose_side_tab(SideTab::Context, window, cx); } else { cx.notify(); }
    }

    /// No Windows e no macOS a página é uma janela filha, por cima de tudo o que a GPUI desenha: qualquer camada sobre o
    /// painel a esconde. Cobre o painel fora de vista (fechado, estreito, sem sessão, visor de arquivos expandido), outra
    /// aba à frente (menu, subagente), as páginas de Configurações e Custos, a caixa de configurações ao vivo, a conexão,
    /// a busca, os painéis presos ao compositor e à barra do topo, os diálogos e folhas do kit e as notificações. A aba
    /// fechada no × sai de `side_tab`, então também esconde. No
    /// Linux a página é desenhada pela própria GPUI, e as camadas passam por cima dela sem precisar escondê-la.
    /// `(visível, coberta)`: coberta = estaria à vista, não fosse uma camada por cima.
    fn browser_visible(&self, window: &mut Window, cx: &mut App) -> (bool, bool) {
        if self.window_tray.hidden { return (false, false); }
        let covered = cfg!(not(target_os = "linux")) && self.layer_on_top(window, cx);
        let in_view = self.side_width(window).is_some() && !self.main_expanded()
            && !self.side_menu_shown() && !self.subagent_tab_open() && self.side_tab() == SideTab::Browser
            && self.settings.is_none() && !self.work_page_open();
        (in_view && !covered, in_view && covered)
    }

    /// Algo do app por cima do conteúdo: a página em janela filha do sistema o cobriria.
    pub(super) fn layer_on_top(&self, window: &mut Window, cx: &mut App) -> bool {
        self.connection_dialog || self.search.open || self.popup_open()
            || window.has_active_dialog(cx) || window.has_active_sheet(cx) || !window.notifications(cx).is_empty()
    }

    /// A sessão aberta é de outra máquina: o navegador dela mora no app de lá, e aqui só se vê a tela dele.
    pub(super) fn session_is_remote(&self) -> bool { self.session_api().is_some_and(|api| !api.is_loopback()) }

    /// Tela remota da sessão aberta, criada na primeira vez com a conexão e o token da máquina dela.
    pub(super) fn remote_browser_for(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<super::remote_browser::RemoteBrowser>> {
        let key = self.side_key()?;
        if let Some(remote) = self.side.remote_browsers.get(&key) { return Some(remote.clone()); }
        let (api, name, server) = (self.session_api()?, self.selected.as_ref()?.name.clone(), self.open_server());
        // O token vai na URL do socket: é o da máquina da sessão, não o do servidor ativo.
        let token = if self.is_active_key(&server) { self.active_token.clone() }
            else { self.server_entry(&server).map(|s| s.token.clone()).unwrap_or_default() };
        let runtime = self.runtime.handle().clone();
        let remote = cx.new(|cx| super::remote_browser::RemoteBrowser::new(name, api, token, runtime, cx));
        let sub_key = key.clone();
        cx.subscribe_in(&remote, window, move |this, _, event: &super::remote_browser::RemoteBrowserEvent, window, cx| match event {
            super::remote_browser::RemoteBrowserEvent::OpenOut { url } => {
                this.open_browser_url_outside(&sub_key, url.clone(), true, window, cx);
            }
            super::remote_browser::RemoteBrowserEvent::TogglePopout => {
                this.toggle_browser_popout(&sub_key, true, window, cx);
            }
        }).detach();
        self.side.remote_browsers.insert(key, remote.clone());
        Some(remote)
    }

    /// A tela remota da sessão aberta, quando ela é de outra máquina, já foi aberta e o agente usa o navegador de lá
    /// (ou o servidor ainda não disse onde ele está).
    pub(super) fn remote_browser_shown(&self) -> Option<Entity<super::remote_browser::RemoteBrowser>> {
        if !self.session_is_remote() || self.pin_place().is_some_and(|place| place != super::browser_use_view::Place::Session) { return None; }
        self.side.remote_browsers.get(&self.side_key()?).cloned()
    }

    /// Onde o agente da sessão aberta navega, quando o servidor dela disse.
    pub(super) fn pin_place(&self) -> Option<super::browser_use_view::Place> {
        #[cfg(not(target_os = "macos"))]
        { self.session_pin().map(|pin| pin.place) }
        #[cfg(target_os = "macos")]
        { None }
    }

    /// A linha "O agente usa" e o aviso da troca, na aba Navegador de sessão de outra máquina.
    pub(super) fn browser_use_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        #[cfg(not(target_os = "macos"))]
        { self.render_browser_use(cx) }
        #[cfg(target_os = "macos")]
        { let _ = cx; Vec::new() }
    }

    /// Sem `browser_host` no macOS, não há navegador de outra máquina a chamar.
    #[cfg(target_os = "macos")]
    pub(super) fn note_session_seen(&mut self, _: &mut Context<Self>) {}

    /// A cada quadro da janela, antes das áreas guardadas desenharem.
    pub(super) fn sync_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "macos"))]
        self.browser_host_focus(window, cx);
        // Escolher a sessão com a janela ativa também é usá-la: o clique na lista é capturado antes da troca.
        #[cfg(not(target_os = "macos"))]
        {
            let key = self.side_key().filter(|_| window.is_window_active());
            if key.is_some() && key != self.browser_hosts.shown {
                self.browser_hosts.shown = key;
                self.note_session_seen(cx);
            }
        }
        // Acabou de passar ao navegador da máquina da sessão: a aba aberta mostra a tela de lá, uma vez.
        #[cfg(not(target_os = "macos"))]
        if self.side_tab() == SideTab::Browser && let Some(key) = self.side_key() {
            let due = self.browser_hosts.remote_due.remove(&key);
            // Sem página deste app na aba (app recém-aberto), a tela de lá aparece sem esperar troca.
            let bare = self.pin_place() == Some(super::browser_use_view::Place::Session) && !self.side.browsers.contains_key(&key)
                && !self.side.remote_browsers.contains_key(&key);
            if due || bare { self.remote_browser_for(window, cx); }
        }
        let (visible, covered) = self.browser_visible(window, cx);
        // A tela remota é desenhada pela GPUI: camada por cima não a esconde, só sair de vista a desconecta.
        let remote = self.remote_browser_shown().map(|r| r.entity_id());
        for (key, view) in self.side.remote_browsers.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>() {
            let detached = self.is_remote_browser_detached(&key, view.entity_id());
            let shown = detached || ((visible || covered) && remote == Some(view.entity_id()));
            view.update(cx, |view, cx| view.set_shown(shown, cx));
        }
        let current = self.browser_key();
        for (key, browser) in self.side.browsers.iter().map(|(k, b)| (k.clone(), b.clone())).collect::<Vec<_>>() {
            let mine = current.as_deref() == Some(key.as_str());
            #[cfg(not(target_os = "macos"))]
            {
                // A lista da máquina dona da sessão, não a do servidor ativo.
                let (server, name) = key.rsplit_once("::").unwrap_or(("", key.as_str()));
                let working = self.session_named(server, name).is_some_and(|s| s.state == "working");
                if browser.read(cx).session_working != working { browser.update(cx, |panel, cx| panel.set_session_working(working, cx)); }
            }
            let detached = self.is_local_browser_detached(&key, browser.entity_id());
            // A tela remota na aba esconde a página deste app: no Windows ela é uma janela por cima de tudo.
            let shown = detached || (visible && mine && remote.is_none());
            #[cfg(target_os = "windows")]
            if !browser.read(cx).released.is_empty() {
                for image in browser.update(cx, |panel, _| std::mem::take(&mut panel.released)) { super::release_image(image, window, cx); }
            }
            if browser.update(cx, |panel, cx| panel.set_shown(shown, !detached && covered && mine, cx)) && shown && !detached {
                // O painel é guardado entre quadros: sem um redesenho dele, a página não volta a se posicionar.
                let id = browser.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(id));
            }
        }
    }

    /// Dono do navegador na tela: a sessão aberta, com a máquina dela; uma chave só no macOS.
    pub(super) fn browser_key(&self) -> Option<String> {
        if !cfg!(target_os = "macos") { self.side_key() } else { Some("*".into()) }
    }

    /// `servidor::sessão` da sessão aberta: dono da aba lembrada e da aba Navegador do painel.
    pub(super) fn side_key(&self) -> Option<String> {
        Some(format!("{}::{}", super::servers::norm(&self.session_server()?), self.selected.as_ref()?.name))
    }

    pub(super) fn browser_for(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<BrowserPanel> {
        // Relido a cada pedido: a conexão da máquina pode só ter chegado agora, e o motor que ainda vai nascer usa este.
        #[cfg(target_os = "linux")]
        let proxy = self.session_proxy(&key);
        if let Some(browser) = self.side.browsers.get(&key) {
            #[cfg(target_os = "linux")]
            browser.update(cx, |panel, _| panel.proxy = proxy);
            return browser.clone();
        }
        let browser = cx.new(|cx| BrowserPanel::new(key.clone(), window, cx));
        #[cfg(target_os = "linux")]
        browser.update(cx, |panel, _| panel.proxy = proxy);
        cx.subscribe_in(&browser, window, |this, browser, event: &PanelEvent, window, cx| match event {
            PanelEvent::Shot { key, bytes } => this.attach_page_shot(key, bytes.clone(), cx),
            #[cfg(not(target_os = "macos"))]
            PanelEvent::Element { key, element, png } => this.attach_page_element(key, element.clone(), png.clone(), cx),
            #[cfg(target_os = "macos")]
            PanelEvent::Element { .. } => {}
            #[cfg(target_os = "linux")]
            PanelEvent::RefreshProxy { key, agent } => {
                if *agent { this.arm_agent(browser, key, cx); } else {
                    let proxy = this.session_proxy(key);
                    browser.update(cx, |panel, _| panel.proxy = proxy);
                }
                update_browser_in_window(&browser, window, cx, |panel, window, cx| panel.proxy_reread(window, cx));
            }
            PanelEvent::Close { key } => { this.drop_browser(key, cx); }
            PanelEvent::OpenOut { key, url } => { this.open_browser_url_outside(key, url.clone(), false, window, cx); }
            PanelEvent::ArdiaCowatch { key, url } => { this.start_ardia_cowatch(key, url.clone(), window, cx); }
            PanelEvent::VisualMark { key, before } => { this.visual_mark(browser.clone(), key, *before, window, cx); }
            #[cfg(target_os = "linux")]
            PanelEvent::TogglePopout { key } => { this.toggle_browser_popout(key, false, window, cx); }
        }).detach();
        self.side.browsers.insert(key, browser.clone());
        browser
    }

    /// O print vai para a mensagem da sessão aberta, como uma imagem colada: o botão só existe com o painel dela à vista.
    /// Se a pessoa trocou de sessão enquanto o print saía, ele não vai para a conversa errada.
    fn attach_page_shot(&mut self, owner: &str, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let Some(key) = self.page_composer(owner, "print") else { return };
        self.attach_png(&key, "pagina", bytes);
        cx.notify();
    }

    /// O campo de mensagem que recebe o que veio do navegador de `owner` (`what`, para o diário): só o da sessão dele.
    fn page_composer(&self, owner: &str, what: &str) -> Option<SessionKey> {
        if self.browser_key().as_deref() != Some(owner) {
            crate::log_line(&format!("nav: page_attach_dropped: {what} de {owner} descartado, outra sessão aberta"));
            return None;
        }
        self.composer_key()
    }

    /// Imagem da página anexada como uma colada (`<prefix>-<n>.png`); devolve o id do anexo, ou mostra por que não entrou.
    fn attach_png(&mut self, key: &SessionKey, prefix: &str, bytes: Vec<u8>) -> Option<u64> {
        let name = format!("{prefix}-{}.png", self.attach_seq + 1);
        match self.add_attachment(key, name, bytes) {
            Ok(()) => Some(self.attach_seq),
            Err(problem) => { self.action_feedback.insert(key.clone(), (problem, true)); None }
        }
    }

    /// Os botões do dono na barra do navegador: `POST .../visual/mark` na sessão dona do painel.
    fn visual_mark(&mut self, browser: Entity<BrowserPanel>, key: &str, before: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (server, name) = key.rsplit_once("::").map(|(s, n)| (s.to_owned(), n.to_owned())).unwrap_or_default();
        let Some(api) = self.api_for(&server) else {
            browser.update(cx, |panel, cx| panel.visual_marked(before, Err((tr_shared("visual_mark_failed", &[("reason", &tr_shared("visual_no_server", &[]))]), false)), cx));
            return;
        };
        let body = serde_json::json!({"moment": if before { "before" } else { "after" }});
        let request = async move { api.server_send(reqwest::Method::POST, &["sessions", &name, "visual", "mark"], Some(body), 90).await };
        super::run(&self.runtime, request, window, cx, move |_: &mut Hangar, result, _, cx| {
            let result = result.map(|_| ()).map_err(|error| {
                let reason = error.detail.clone();
                crate::log_line(&format!("visual.mark_failed status={:?} code={}", error.status, error.code.as_deref().unwrap_or("-")));
                (tr_shared("visual_mark_failed", &[("reason", &reason)]), error.code.as_deref() == Some("visual_no_before"))
            });
            browser.update(cx, |panel, cx| panel.visual_marked(before, result, cx));
        });
    }

    /// `hangar-preview open` → backend → evento `nav` na lista da máquina `server` (chave normalizada), ativa ou não.
    /// Com a sessão na tela a aba Navegador vem à frente; fora dela o navegador nasce escondido, o CLI já o dirige, e a
    /// aba aparece quando a sessão for aberta.
    pub(super) fn receive_nav(&mut self, server: &str, data: serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") { return; }
        let owner = self.machine_api(server);
        let (key, name, url) = match nav_route::nav_target(server, owner.as_ref().map(Api::is_loopback), &data) {
            nav_route::Nav::Open { key, name, url } => (key, name, url),
            // Sessão de outra máquina: o app de lá abre; aqui só fica registrado, sem a url (pode levar bilhete).
            nav_route::Nav::Skip(code) => {
                let name = data["name"].as_str().unwrap_or("");
                return crate::log_line(&format!("nav: {code}: pedido de {name} na máquina {server} não abre neste app"));
            }
        };
        let browser = self.browser_for(key.clone(), window, cx);
        // Pausado pela pessoa, o agente não troca a página dela; o `open` do CLI pergunta o `estado` e devolve o erro.
        update_browser_in_window(&browser, window, cx, |panel, window, cx| if panel.agent_paused() {
            crate::log_line(&format!("nav: nav_paused: pedido de {name} ignorado, navegador pausado pela pessoa"));
        } else if nav_route::opens_in_new_tab(&url) {
            // A comparação de prints abre ao lado: a aba da página em edição continua onde estava.
            let _ = panel.open_tab(Some(url), By::Agent, window, cx);
        } else { panel.go(url, By::Agent, window, cx) });
        if self.browser_key().as_deref() == Some(key.as_str()) { self.show_browser_tab(window, cx); } else {
            self.side.browser_open.insert(key.clone());
            self.side.tabs.insert(key, SideTab::Browser);
        }
        if let Some(api) = owner {
            // Sem a confirmação o backend manda o mesmo `nav` de novo na próxima conexão, que renavega e traz a aba de volta.
            self.runtime.spawn(async move {
                if let Err(e) = api.server_send(reqwest::Method::DELETE, &["sessions", &name, "nav"], None, 15).await {
                    crate::log_line(&format!("nav: nav_confirm_failed: confirmação do pedido de {name} falhou (status {:?}), ele volta na próxima conexão", e.status));
                }
            });
        }
    }

    /// `/cdp/browser/<nome>` sem token: a sessão é de um servidor desta máquina (ativo ou não), e o navegador dela nasce
    /// (escondido, como no `hangar-preview open` fora da tela) se ainda não existir. Devolve a chave.
    #[cfg(target_os = "linux")]
    fn open_for_cdp(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<String, (u16, String)> {
        let listed = |key: &str, sessions: &[SessionInfo]| sessions.iter().chain(self.linked.of(key)).any(|s| s.name == name);
        let active = (self.active_key(), self.api.as_ref().is_some_and(Api::is_loopback), listed(&self.active_key(), &self.sessions));
        let others = self.remote.iter().map(|(key, list)| (key.clone(), list.api.as_ref().is_some_and(Api::is_loopback), listed(key, &list.sessions)));
        let key = nav_route::cdp_owner(name, std::iter::once(active).chain(others).collect::<Vec<_>>())?;
        let browser = self.browser_for(key.clone(), window, cx);
        update_browser_in_window(&browser, window, cx, |panel, window, cx| if panel.starting.is_none() && panel.engine().is_none_or(|e| !e.alive()) {
            panel.go("about:blank".into(), By::Agent, window, cx);
        });
        // A aba aparece na sessão; a da tela não troca de aba sozinha.
        self.side.browser_open.insert(key.clone());
        if self.browser_key().as_deref() != Some(key.as_str()) { self.side.tabs.insert(key.clone(), SideTab::Browser); }
        cx.notify();
        Ok(key)
    }

    /// Pedido do servidor local: vai ao navegador da sessão pedida, esteja ela na tela ou não.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn dispatch_preview(&mut self, request: crate::browser::server::Request, window: &mut Window, cx: &mut Context<Self>) {
        use crate::browser::server::Request;
        let missing = |key: &str| format!("erro: a sessao {key} nao tem navegador aberto");
        let (key, verb, args, tab, secret, deadline, changes, reply) = match request {
            Request::Command { key, verb, args, tab, secret, deadline, changes, reply } => (key, verb, args, tab, secret, deadline, changes, reply),
            Request::Cdp { key, method, params, mut reply } => {
                // O pedido de screencast do celular fica guardado: a aba que entrar na tela o repete.
                if let Some(b) = self.side.browsers.get(&key) { b.read(cx).remember_screencast(&method, &params); }
                let Some(cdp) = self.side.browsers.get(&key).and_then(|b| b.read(cx).relay_cdp()) else { let _ = reply.send(Err(missing(&key))); return };
                let call = cdp.call(&method, params);
                return cx.spawn(async move |_, _| {
                    use futures::future::{Either, select};
                    // Quem pediu desistiu: a espera acaba junto, senão o print seguiria sendo reenviado para ninguém.
                    let answer = match select(std::pin::pin!(call), reply.cancellation()).await { Either::Left((r, _)) => r, Either::Right(_) => return };
                    let _ = reply.send(answer);
                }).detach();
            }
            Request::Watch { key, viewer, reply } => {
                match self.side.browsers.get(&key).cloned() {
                    Some(b) => b.update(cx, |panel, cx| {
                        #[cfg(target_os = "windows")]
                        panel.touch(cx);
                        #[cfg(target_os = "linux")]
                        drop(panel.touch(cx));
                        panel.watch(viewer, reply, cx)
                    }),
                    None => { let _ = reply.send(Err(missing(&key))); }
                }
                return;
            }
            Request::Unwatch { key, id } => {
                if let Some(b) = self.side.browsers.get(&key).cloned() {
                    b.update(cx, |panel, cx| {
                        panel.unwatch(id);
                        #[cfg(target_os = "linux")]
                        if !panel.shown && panel.viewer.borrow().is_none() { panel.schedule_sleep(cx); }
                        #[cfg(not(target_os = "linux"))]
                        let _ = cx;
                    });
                }
                return;
            }
            #[cfg(target_os = "linux")]
            Request::Pipe { key, reply } => {
                let Some(browser) = self.side.browsers.get(&key).cloned() else {
                    let _ = reply.send(Err(missing(&key)));
                    return;
                };
                let (wake, lease) = browser.update(cx, |panel, cx| {
                    let lease = crate::browser::server::PipeLease::new(panel.cdp_clients.clone());
                    let wake = panel.touch(cx);
                    (wake, lease)
                });
                let browser = browser.downgrade();
                cx.spawn(async move |_, cx| {
                    wake.await;
                    let found = browser.read_with(cx, |panel, _| {
                        panel.engine().filter(|e| e.alive()).map(|e| e.port())
                    }).ok().flatten();
                    let _ = reply.send(found.map(|(port, target)| (port, target, lease)).ok_or_else(|| missing(&key)));
                }).detach();
                return;
            }
            #[cfg(target_os = "linux")]
            Request::Open { name, reply } => { let _ = reply.send(self.open_for_cdp(&name, window, cx)); return; }
        };
        self.run_verb(key, verb, args, tab, secret, deadline, changes, reply, cx);
    }

    /// Um verbo do `/cmd` no navegador da sessão `key`: o executor do servidor local e do canal anfitrião.
    /// `deadline`: até quando quem pediu espera, contado da chegada do pedido; o controlador solta a vez antes.
    /// `tab`: a aba onde o verbo age (`aba`), sem trocar a ativa; `None` = a ativa. `changes`: a resposta da ação diz o
    /// que mudou na página.
    #[cfg(not(target_os = "macos"))]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_verb(&mut self, key: String, verb: String, args: Vec<String>, tab: Option<i64>,
        secret: Option<crate::browser::control::Secret>, deadline: Option<std::time::Instant>, changes: bool,
        reply: futures::channel::oneshot::Sender<crate::browser::control::Reply>, cx: &mut Context<Self>) {
        use crate::browser::control::Reply;
        fn answer(reply: futures::channel::oneshot::Sender<Reply>, text: String) { let _ = reply.send(Reply::Text(text)); }
        fn refuse(reply: futures::channel::oneshot::Sender<Reply>, refusal: Reply) { let _ = reply.send(refusal); }
        let missing = |key: &str| unavailable(key, false, None);
        if verb == "login" {
            let Some(browser) = self.side.browsers.get(&key).cloned() else { return refuse(reply, missing(&key)) };
            let site = match args.first().map(|a| crate::browser::chrome_import::site_of(a)) {
                Some(None) => return refuse(reply, Reply::Error("bad_request", "erro: login [site]: site invalido (ex.: hangar-preview login github.com)".into())),
                Some(site) => site,
                None => None,
            };
            browser.update(cx, |panel, cx| panel.request_login(site, reply, cx));
            // A linha de aprovação fica no painel Navegador da sessão: é ele que aparece quando a pessoa abre a sessão.
            self.side.browser_open.insert(key.clone());
            self.side.tabs.insert(key, SideTab::Browser);
            cx.notify();
            return;
        }
        if verb == "close" {
            return if self.drop_browser(&key, cx) { answer(reply, "ok: close".into()) } else { refuse(reply, missing(&key)) };
        }
        let Some(browser) = self.side.browsers.get(&key).cloned() else { return refuse(reply, missing(&key)) };
        if verb == "downloads" { return answer(reply, downloads_report(&browser.read(cx).downloads)); }
        // Abrir, trocar e fechar aba precisam da janela, que o pedido não traz: o painel a pede depois deste turno.
        if verb.starts_with("tab-") {
            cx.spawn(async move |_, cx| {
                let handle = browser.read_with(cx, |panel, _| panel.window);
                let done = cx.update_window(handle, |_, window, cx| browser.update(cx, |panel, cx| panel.tab_verb(&verb, &args, window, cx)));
                let _ = reply.send(done.unwrap_or_else(|_| Reply::Error("app_closing", "erro: a janela do app fechou".into())));
            }).detach();
            return;
        }
        let (active, count) = { let panel = browser.read(cx); (panel.tabs.active(), panel.tabs.list().count()) };
        // `aba` escolhe o controlador daquela aba sem trocar a ativa; a própria ativa é como sem `aba`.
        let hidden = match tab {
            None => None,
            Some(n) => match u32::try_from(n).ok().filter(|id| browser.read(cx).tabs.get(*id).is_some()) {
                Some(id) if Some(id) == active => None,
                Some(id) => Some(id),
                None => return refuse(reply, Reply::Error("tab_missing", format!("erro: a sessao {key} nao tem a aba {n}"))),
            },
        };
        #[cfg(target_os = "windows")]
        let woke = browser.update(cx, |panel, cx| match hidden { None => panel.touch(cx), Some(id) => panel.touch_tab(id, cx) });
        #[cfg(target_os = "linux")]
        let wake = browser.update(cx, |panel, cx| match hidden { None => panel.touch(cx), Some(id) => panel.touch_tab(id, cx) });
        let ctl = match browser.read(cx).verb_controller(hidden) { Ok(ctl) => ctl, Err(refusal) => return refuse(reply, refusal) };
        let which = tab_suffix(&verb, count, hidden.or(active));
        // Os caminhos viram arquivos desta máquina antes do verbo, fora da vez da página: quem confere é o servidor da sessão.
        let files = if verb == "upload" {
            let (target, paths) = match crate::browser::control::upload_args(&args) {
                Ok(parsed) => parsed,
                Err(e) => return refuse(reply, Reply::Error("upload_failed", format!("erro: {e}"))),
            };
            Some((target, self.runtime.spawn(self.browser_upload_files(&key, paths, UPLOAD_COPY_MAX))))
        } else { None };
        let browser = browser.downgrade();
        let closed_key = key.clone();
        let _ = browser.update(cx, |panel, cx| {
            panel.agent_started();
            if let Some(id) = hidden { panel.agent_mark = Some(id); cx.notify(); }
        });
        #[cfg(target_os = "windows")]
        let settle = woke.then(|| cx.background_executor().timer(WAKE_SETTLE));
        cx.spawn(async move |_, cx| {
            #[cfg(target_os = "windows")]
            if let Some(settle) = settle { settle.await; }
            #[cfg(target_os = "linux")]
            wake.await;
            let resolved = match files {
                None => Ok(args),
                Some((target, files)) => match files.await {
                    // Fechado no meio da conferência: as cópias desta chamada não ficam (as de um navegador reaberto, sim).
                    Ok(Ok(files)) if browser.update(cx, |_, _| ()).is_err() => {
                        let root = crate::browser::server::upload_dir(&closed_key);
                        for dir in files.iter().filter_map(|f| std::path::Path::new(f).parent()) {
                            if root.as_ref().is_some_and(|root| dir.starts_with(root)) && let Err(e) = std::fs::remove_dir_all(dir) {
                                crate::log_line(&format!("nav: copia do upload de {closed_key} nao apagada: {e}"));
                            }
                        }
                        Err("erro: upload: o navegador da sessão fechou durante a conferência dos arquivos".to_owned())
                    }
                    Ok(Ok(files)) => Ok(target.into_iter().chain(files).collect::<Vec<_>>()),
                    Ok(Err(e)) => Err(if e.starts_with("erro:") { e } else { format!("erro: {e}") }),
                    Err(e) => Err(format!("erro: upload: a conferência dos arquivos parou: {e}")),
                },
            };
            let mut done = match resolved {
                Ok(args) => ctl.run_showing(&verb, &args, secret, deadline, changes).await,
                Err(refusal) => Reply::Error("upload_failed", refusal),
            };
            if let (Some(which), Reply::Text(text)) = (&which, &mut done) && !text.starts_with("erro:") { text.push_str(which); }
            let _ = reply.send(done);
            let _ = browser.update(cx, |panel, cx| {
                // O `shot` com `aba` trouxe a escondida para a frente da janela dela no Chromium: a ativa volta.
                #[cfg(target_os = "linux")]
                if hidden.is_some() && verb == "shot" { panel.front_active(); }
                panel.agent_finished(cx);
                #[cfg(target_os = "linux")]
                match hidden {
                    Some(id) => panel.schedule_tab_sleep(id, cx),
                    None => panel.schedule_sleep(cx),
                }
            });
        }).detach();
    }

    /// Tira o navegador da sessão `key` (verbo `close`, o × da última aba e sessão encerrada): sidecar, cópias de
    /// upload e a aba do painel lateral saem junto. Diz se havia navegador.
    fn drop_browser(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        self.close_detached_local(key, cx);
        let Some(browser) = self.side.browsers.remove(key) else { return false };
        #[cfg(not(target_os = "macos"))]
        {
            browser.read(cx).end_viewer();
            crate::browser::server::remove_sidecar(key);
            crate::browser::server::remove_uploads(key);
        }
        drop(browser);
        // Sem nenhum navegador aberto, solta a alça pré-aquecida para o último `Rc<Browser>` cair e o Chromium encerrar.
        #[cfg(target_os = "linux")]
        if self.side.browsers.is_empty() { self.side.warm = None; }
        self.side.browser_open.remove(key);
        cx.notify();
        true
    }

    /// Remove navegadores (locais e remotos) de sessões que saíram de uma lista boa da máquina `server`. A sessão
    /// aberta e as que estão trocando de conta ou de nome ficam, pois somem brevemente da lista e podem voltar.
    pub(super) fn forget_closed_browsers(&mut self, server: &str, gone: &[String], cx: &mut Context<Self>) {
        if gone.is_empty() { return; }
        let open = self.selected.as_ref().filter(|_| self.open_server() == server).map(|s| s.name.as_str());
        let busy = |name: &str| {
            let target = super::sidebar::Target::new(server, name);
            self.sidebar.moving.contains_key(&target) || self.is_renaming(&target)
        };
        let keys = closed_browser_keys(server, gone, open, busy);
        for key in keys {
            #[cfg(not(target_os = "macos"))]
            self.drop_browser(&key, cx);
            self.close_detached_browser(&key, cx);
            if let Some(remote) = self.side.remote_browsers.remove(&key) {
                remote.update(cx, |view, cx| view.set_shown(false, cx));
            }
            self.side.tabs.remove(&key);
            #[cfg(not(target_os = "macos"))]
            { self.browser_hosts.pins.remove(&key); self.browser_hosts.remote_due.remove(&key); }
        }
    }
}

/// Chaves `server::name` elegíveis para poda quando `gone` sai da lista da máquina `server`.
fn closed_browser_keys(server: &str, gone: &[String], open: Option<&str>, busy: impl Fn(&str) -> bool) -> Vec<String> {
    gone.iter()
        .filter(|name| open != Some(name.as_str()) && !busy(name.as_str()))
        .map(|name| format!("{server}::{name}"))
        .collect()
}

impl BrowserPanel {
    /// O controlador onde um verbo do agente age: o da ativa, ou o da aba escondida `hidden`. Página caída ou que ainda
    /// não nasceu volta o motivo.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn verb_controller(&self, hidden: Option<TabId>) -> Result<Ctl, crate::browser::control::Reply> {
        let Some(id) = hidden else {
            let fell = self.engine().is_some_and(|e| !e.alive());
            return self.controller().filter(|_| !fell).ok_or_else(|| unavailable(&self.key, fell, self.engine_status()));
        };
        let Some(slot) = self.tabs.get(id) else {
            return Err(crate::browser::control::Reply::Error("tab_missing", format!("erro: a sessao {} nao tem a aba {id}", self.key)));
        };
        let t = slot.borrow();
        #[cfg(target_os = "linux")]
        let page = t.popup.as_ref().map(|p| p.engine.clone()).or_else(|| t.engine());
        #[cfg(not(target_os = "linux"))]
        let page = t.engine();
        let fell = page.is_some_and(|e| !e.alive());
        let status = match &t.engine {
            Some(Err(e)) => Some(Err(e.as_str())),
            Some(Ok(_)) => Some(Ok(())),
            None => t.starting.is_some().then_some(Ok(())),
        };
        t.controller.clone().filter(|_| !fell).ok_or_else(|| unavailable(&self.key, fell, status))
    }

    /// `tab-list`, `tab-new`, `tab-switch` e `tab-close`, com os textos do Electron. A ativa é uma só, a mesma da tela.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn tab_verb(&mut self, verb: &str, args: &[String], window: &mut Window, cx: &mut Context<Self>) -> crate::browser::control::Reply {
        use crate::browser::control::Reply;
        let key = self.key.clone();
        let wrong_number = || Reply::Error("bad_request", "erro: tab precisa do numero da aba (veja: hangar-preview tab list)".into());
        let missing = |id: TabId| Reply::Error("tab_missing", format!("erro: a sessao {key} nao tem a aba {id}"));
        let number = |arg: &String| arg.trim().parse::<TabId>().ok();
        // Pausado pela pessoa, o agente não abre, troca nem fecha aba: a faixa é a da tela dela. Só a lista responde.
        if verb != "tab-list" && self.paused.is_some() {
            return Reply::Error("browser_paused", crate::browser::control::PAUSED.into());
        }
        match verb {
            "tab-list" => Reply::Text(tab_list(&self.tab_rows(), self.tabs.active())),
            "tab-new" => {
                let Some(url) = args.first().map(|u| u.trim()).filter(|u| !u.is_empty()) else {
                    return Reply::Error("bad_request", "erro: tab new precisa de uma url".into());
                };
                if !model::allowed_navigation(url) { return Reply::Error("bad_request", format!("erro: {url} nao e um endereco http(s)")); }
                match self.open_tab(Some(url.to_owned()), By::Agent, window, cx) {
                    Ok(id) => Reply::Text(format!("ok: aba {id} {url}")),
                    Err(()) => Reply::Error("tabs_full", format!("erro: a sessao {key} ja tem {MAX_TABS} abas")),
                }
            }
            "tab-switch" => {
                let Some(id) = args.first().and_then(number) else { return wrong_number() };
                if self.switch_tab(id, window, cx) { Reply::Text(format!("ok: aba {id} ativa")) } else { missing(id) }
            }
            "tab-close" => {
                let id = match args.first() {
                    None => self.active_id(),
                    Some(arg) => match number(arg) { Some(id) => id, None => return wrong_number() },
                };
                if !self.close_tab(id, window, cx) { return missing(id); }
                if self.tabs.active().is_none() { Reply::Text("ok: navegador fechado".into()) } else { Reply::Text(format!("ok: aba {id} fechada")) }
            }
            _ => Reply::Error("unknown_verb", format!("erro: verbo desconhecido: {verb}")),
        }
    }

    /// Alguém vai usar a aba escondida `id` (verbo com `aba`): acorda a página dela e recomeça a contagem.
    #[cfg(target_os = "windows")]
    pub(super) fn touch_tab(&mut self, id: TabId, cx: &mut Context<Self>) -> bool {
        let woke = self.tab_engine(id).is_some_and(|engine| engine.wake());
        self.schedule_tab_sleep(id, cx);
        woke
    }

    /// Alguém vai usar a aba escondida `id` no Linux (verbo com `aba`): acorda se congelada e devolve a espera até
    /// confirmar `active`.
    #[cfg(target_os = "linux")]
    pub(super) fn touch_tab(&mut self, id: TabId, cx: &mut Context<Self>) -> crate::browser::Wake {
        let wake = self.tab_engine(id).map_or_else(crate::browser::Wake::ready, |engine| engine.wake());
        self.schedule_tab_sleep(id, cx);
        wake
    }

    /// Aba escondida, sem verbo do agente e sem carga em voo por `SLEEP_AFTER`: descansa como a do painel escondido.
    #[cfg(not(target_os = "macos"))]
    fn schedule_tab_sleep(&self, id: TabId, cx: &mut Context<Self>) {
        let Some(slot) = self.tabs.get(id).cloned() else { return };
        let turn = { let mut t = slot.borrow_mut(); t.idle += 1; t.idle };
        let (timer, slot) = (cx.background_executor().timer(SLEEP_AFTER), Rc::downgrade(&slot));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |panel, cx| {
                let Some(slot) = slot.upgrade() else { return };
                if panel.tabs.active() == Some(id) || slot.borrow().idle != turn { return; }
                let (busy, engine) = {
                    let t = slot.borrow();
                    let busy = t.controller.as_ref().is_some_and(|c| c.busy());
                    #[cfg(target_os = "linux")]
                    let busy = busy || panel.agent_running > 0 || t.page.loading || t.page.dialog.is_some() || t.popup.is_some();
                    (busy, (!busy).then(|| t.engine()).flatten())
                };
                if busy { return panel.schedule_tab_sleep(id, cx); }
                if let Some(engine) = engine { engine.sleep(); }
            });
        }).detach();
    }
}

/// O prazo do Chrome para a página copiar depois de um gesto (`navigator.userActivation`).
#[cfg(target_os = "linux")]
const COPY_WINDOW: Duration = Duration::from_secs(5);

/// A página da aba `tab` pode copiar em `now`, dados a aba e a hora do último gesto da pessoa.
#[cfg(target_os = "linux")]
fn may_copy(gesture: Option<(TabId, Duration)>, tab: TabId, now: Duration) -> bool {
    gesture.is_some_and(|(at, when)| at == tab && now.saturating_sub(when) <= COPY_WINDOW)
}

/// Uma abertura de app por aba a cada `EXTERNAL_PACE`: página que repete `location = 'zoommtg:…'` não abre o app sem parar.
const EXTERNAL_PACE: Duration = Duration::from_secs(2);

/// Expressão que devolve o cursor CSS do elemento no ponto `x`,`y` da página.
#[cfg(not(target_os = "macos"))]
pub(super) fn cursor_at(x: f32, y: f32) -> String {
    format!("(()=>{{const e=document.elementFromPoint({x},{y});if(!e)return 'default';const c=getComputedStyle(e).cursor;if(c!=='auto')return c;const t=e.tagName;if(e.isContentEditable||t==='TEXTAREA'||(t==='INPUT'&&!/^(button|submit|reset|checkbox|radio|file|image|range|color)$/i.test(e.type)))return 'text';return 'default'}})()")
}

#[cfg(not(target_os = "macos"))]
pub(super) fn cursor_style(css: Option<&str>) -> CursorStyle {
    match css {
        Some("pointer") => CursorStyle::PointingHand,
        Some("text" | "vertical-text") => CursorStyle::IBeam,
        Some("crosshair") => CursorStyle::Crosshair,
        Some("grab") => CursorStyle::OpenHand,
        Some("grabbing" | "move") => CursorStyle::ClosedHand,
        Some("ew-resize" | "col-resize") => CursorStyle::ResizeLeftRight,
        Some("ns-resize" | "row-resize") => CursorStyle::ResizeUpDown,
        Some("not-allowed" | "no-drop") => CursorStyle::OperationNotAllowed,
        _ => CursorStyle::Arrow,
    }
}

/// A aba pode abrir app agora, dado quando abriu o último; tempos contados do início do processo.
pub(super) fn external_paced(last: Option<Duration>, now: Duration) -> bool { last.is_none_or(|at| now.saturating_sub(at) >= EXTERNAL_PACE) }

pub(super) static EXTERNAL_EPOCH: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);

thread_local! {
    /// Última abertura de app por navegador e aba.
    static EXTERNAL_LAST: RefCell<std::collections::HashMap<(String, TabId), Duration>> = RefCell::default();
}

impl BrowserPanel {
    /// Endereço de app da máquina pedido pela página da aba `tab`: `hangar://` (retorno de login) volta a este app pela
    /// mesma fila do link aberto pelo sistema; o resto, o sistema abre. A navegação já foi cancelada na página.
    fn open_external(&self, tab: TabId, url: &str, cx: &mut App) {
        let now = EXTERNAL_EPOCH.elapsed();
        let paced = EXTERNAL_LAST.with_borrow_mut(|last| {
            let key = (self.key.clone(), tab);
            let paced = external_paced(last.get(&key).copied(), now);
            if paced { last.insert(key, now); }
            paced
        });
        if !paced { return crate::log_line("nav: app da maquina pedido de novo pela mesma aba em menos de 2 s; recusado"); }
        open_external(url, cx);
    }
}

pub(super) fn open_external(url: &str, cx: &mut App) {
    if url.starts_with("hangar://") {
        // Convite e par só entram pelo link que a pessoa abriu ou colou: a página não põe o diálogo na frente dela.
        if super::invite::opens_invite_dialog(url) {
            return crate::log_line("nav: link hangar:// de convite ou par vindo de pagina recusado");
        }
        // Abrir o microfone do assistente é da pessoa, pelo atalho dela.
        if super::own_assistant::is_talk_link(url) { return crate::log_line("nav: link hangar:// do assistente vindo de pagina recusado"); }
        if let Some(links) = cx.try_global::<crate::AppLinks>() { let _ = links.0.try_send(url.to_owned()); }
        return;
    }
    cx.open_url(url);
}

/// Teto para trazer de outra máquina o arquivo do `upload`: quem pediu espera até 45 s pelo app, e o verbo vem depois.
#[cfg(not(target_os = "macos"))]
const UPLOAD_COPY_MAX: Duration = Duration::from_secs(25);

/// Por que o verbo não chega à página da sessão `key`: `fell`, a página caiu; `status`, o motor que ainda não atende.
#[cfg(not(target_os = "macos"))]
fn unavailable(key: &str, fell: bool, status: Option<Result<(), &str>>) -> crate::browser::control::Reply {
    use crate::browser::control::Reply;
    if fell { return Reply::Error("page_gone", format!("erro: a pagina da sessao {key} caiu; abra de novo com hangar-preview open <url>")); }
    match status {
        Some(Err(e)) => Reply::Error("browser_start_failed", format!("erro: o navegador da sessao {key} falhou ao iniciar: {e}")),
        Some(Ok(())) => Reply::Error("browser_starting", format!("erro: o navegador da sessao {key} ainda esta iniciando, tente de novo em instantes")),
        None => Reply::Error("browser_not_open", format!("erro: a sessao {key} nao tem navegador aberto")),
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use crate::browser::control::Reply;

    fn code(r: Reply) -> Option<&'static str> { match r { Reply::Error(code, _) => Some(code), _ => None } }

    #[test]
    fn a_tab_opens_an_app_at_most_once_every_two_seconds() {
        use std::time::Duration;
        assert!(super::external_paced(None, Duration::from_secs(5)), "a primeira abre");
        assert!(!super::external_paced(Some(Duration::from_secs(5)), Duration::from_millis(6_500)), "repetida em 1,5 s não abre");
        assert!(super::external_paced(Some(Duration::from_secs(5)), Duration::from_secs(7)), "depois de 2 s abre de novo");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_copies_only_right_after_a_gesture_in_its_own_tab() {
        use std::time::Duration;
        let clicked = Some((1, Duration::from_secs(10)));
        assert!(super::may_copy(clicked, 1, Duration::from_secs(12)), "logo depois do clique");
        assert!(!super::may_copy(clicked, 1, Duration::from_secs(16)), "gesto antigo");
        assert!(!super::may_copy(clicked, 2, Duration::from_secs(12)), "gesto noutra aba");
        assert!(!super::may_copy(None, 1, Duration::from_secs(12)), "agente ou página sozinha");
    }

    #[test]
    fn a_verb_that_never_reaches_the_page_says_why() {
        assert_eq!(code(super::unavailable("s::a", true, Some(Ok(())))), Some("page_gone"));
        assert_eq!(code(super::unavailable("s::a", false, Some(Err("sem gpu")))), Some("browser_start_failed"));
        assert_eq!(code(super::unavailable("s::a", false, Some(Ok(())))), Some("browser_starting"));
        assert_eq!(code(super::unavailable("s::a", false, None)), Some("browser_not_open"));
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tab_tests {
    use super::*;
    // O glob traz o `test` do gpui, e o `#[::gpui::test]` gera um `#[test]` que voltaria nele.
    use core::prelude::v1::test;
    use crate::browser::relay;
    use ::gpui::TestAppContext;
    use serde_json::json;

    fn entry(guid: &str, state: model::DownloadState, received: u64, total: Option<u64>) -> DownloadEntry {
        DownloadEntry { item: model::Download { guid: guid.into(), file: "nota.pdf".into(), url: "https://nfse.test/nota.pdf".into(), received, total, state }, tab: 1, at: 0. }
    }

    #[test]
    fn tab_list_marks_the_active_and_fills_an_empty_title() {
        let rows = vec![(1, "https://a.test/".to_owned(), "Primeira".to_owned()), (3, "about:blank".to_owned(), " ".to_owned())];
        assert_eq!(tab_list(&rows, Some(3)), "  1  Primeira  https://a.test/\n* 3  -  about:blank");
    }

    #[test]
    fn downloads_report_has_one_line_per_download_and_says_when_there_is_none() {
        assert_eq!(downloads_report(&[]), "nenhum download nesta sessao");
        let done = std::path::PathBuf::from("/home/eu/Downloads/nota.pdf");
        let mut items = [
            entry("a", model::DownloadState::Completed { path: done }, 2048, Some(2048)),
            entry("b", model::DownloadState::InProgress, 1024, Some(4096)),
            entry("c", model::DownloadState::Failed { reason: "conexao caiu".into() }, 0, None),
        ];
        // Link assinado: a assinatura não chega ao agente.
        items[1].item.url = "https://nfse.test/nota.pdf?X-Amz-Signature=segredo&token=t#p2".into();
        let lines: Vec<String> = downloads_report(&items).lines().map(str::to_owned).collect();
        assert_eq!(lines, [
            "concluido /home/eu/Downloads/nota.pdf  2,0 KB  https://nfse.test/nota.pdf",
            "baixando nota.pdf  1,0 KB de 4,0 KB  https://nfse.test/nota.pdf",
            "falhou (conexao caiu) nota.pdf  0 B  https://nfse.test/nota.pdf",
        ]);
    }

    #[test]
    fn the_download_list_drops_the_oldest_finished_one_never_one_in_progress() {
        let mut list: Vec<DownloadEntry> = (0..DOWNLOADS_KEPT).map(|i| entry(&format!("g{i}"), model::DownloadState::InProgress, 0, None)).collect();
        list[3].item.state = model::DownloadState::Canceled;
        list[7].item.state = model::DownloadState::Failed { reason: "x".into() };
        list.push(entry("novo", model::DownloadState::Canceled, 0, None));
        trim_downloads(&mut list, "novo");
        assert_eq!(list.len(), DOWNLOADS_KEPT);
        assert!(list.iter().all(|d| d.item.guid != "g3"), "sai o terminado mais antigo");
        assert!(["g0", "g7", "novo"].iter().all(|g| list.iter().any(|d| d.item.guid == *g)), "o mais antigo baixando e o recém-chegado ficam");
        // Todos baixando: ninguém sai, e a lista passa do teto até um acabar.
        let mut busy: Vec<DownloadEntry> = (0..=DOWNLOADS_KEPT).map(|i| entry(&format!("b{i}"), model::DownloadState::InProgress, 0, None)).collect();
        trim_downloads(&mut busy, &format!("b{DOWNLOADS_KEPT}"));
        assert_eq!(busy.len(), DOWNLOADS_KEPT + 1);
        // Cada fim poda até o teto, sem tirar o que acabou de terminar: depois do último, a lista volta a 50.
        for i in 0..=DOWNLOADS_KEPT {
            let guid = format!("b{i}");
            busy.iter_mut().find(|d| d.item.guid == guid).expect("ainda na lista").item.state = model::DownloadState::Canceled;
            trim_downloads(&mut busy, &guid);
            assert!(busy.iter().any(|d| d.item.guid == guid), "{guid} acabou agora e fica");
        }
        assert_eq!(busy.len(), DOWNLOADS_KEPT);
    }

    #[test]
    fn the_agent_console_hears_the_end_of_every_download_once() {
        use model::DownloadState::{Canceled, Completed, Failed, InProgress};
        let item = |state| entry("g", state, 2048, Some(2048)).item;
        assert_eq!(download_console_line(Some(&InProgress), &item(Failed { reason: "conexao caiu".into() })),
            Some(("download falhou", "nota.pdf: conexao caiu".to_owned())));
        assert_eq!(download_console_line(Some(&InProgress), &item(Canceled)), Some(("download cancelado", "nota.pdf".to_owned())));
        assert_eq!(download_console_line(None, &item(Failed { reason: "sem pasta".into() })),
            Some(("download falhou", "nota.pdf: sem pasta".to_owned())), "negado já no início");
        let done = item(Completed { path: "/d/nota.pdf".into() });
        assert_eq!(download_console_line(Some(&InProgress), &done).map(|(level, _)| level), Some("download concluido"));
        assert_eq!(download_console_line(Some(&done.state), &done), None, "aviso repetido não repete a linha");
        assert_eq!(download_console_line(Some(&InProgress), &item(InProgress)), None);
    }

    #[test]
    fn programs_and_scripts_ask_before_opening() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["setup.exe", "instalar.MSI", "rodar.sh", "app.AppImage", "pacote.deb", "macro.vbs"] {
            assert!(risky_file(&dir.path().join(name)), "{name}");
        }
        // O que o Windows e o Linux também executam direto ao abrir.
        for name in ["protetor.scr", "velho.COM", "relatorio.hta", "atalho.lnk", "nota.pif", "painel.cpl", "rodar.wsf", "macro.vbe",
            "script.jse", "chaves.reg", "patch.msp", "pacote.msix", "pacote.appx", "modulo.psm1", "abrir.desktop"] {
            assert!(risky_file(&dir.path().join(name)), "{name}");
        }
        for name in ["planilha.xlsx", "foto.jpg", "nota.xml", "dados.csv"] {
            let plain = dir.path().join(name);
            std::fs::write(&plain, "x").unwrap();
            assert!(!risky_file(&plain), "{name}");
        }
        let pdf = dir.path().join("nota.pdf");
        std::fs::write(&pdf, "pdf").unwrap();
        assert!(!risky_file(&pdf));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&pdf, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(risky_file(&pdf), "arquivo com bit de execução também pergunta");
        }
    }

    #[test]
    fn the_download_host_drops_www_and_keeps_the_port() {
        assert_eq!(download_host("https://www.nfse.gov.br/x.pdf"), "nfse.gov.br");
        assert_eq!(download_host("http://localhost:5173/a.csv"), "localhost:5173");
        assert_eq!(download_host("nada"), "");
    }

    /// O verbo em voo clona o controlador da aba em que começou (`run_verb`): trocar de aba não o leva para outra.
    #[cfg(target_os = "linux")]
    #[::gpui::test]
    fn a_verb_in_flight_stays_on_the_tab_it_started_on(cx: &mut TestAppContext) {
        use crate::browser::{cdp::Cdp, control::{CdpPage, Controller}};
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let (session, _pipe) = Cdp::contract_peer("proof-tab-one");
        let first = panel.update(cx, |panel, cx| {
            let ctl = Rc::new(Controller::new(CdpPage { cdp: session.clone(), executor: cx.background_executor().clone() }, true));
            panel.controller = Some(ctl.clone());
            ctl
        });
        let in_flight = panel.read_with(cx, |panel, _| panel.verb_controller(None).ok().expect("controlador da ativa"));
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Ok(2));
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.tabs.active(), Some(2));
            assert!(panel.controller().is_none(), "a aba nova ainda não tem página");
            assert!(Rc::ptr_eq(&in_flight, &first), "o verbo em voo segue com o controlador da aba 1");
            let hidden = panel.verb_controller(Some(1)).ok().expect("a aba escondida atende o verbo com aba");
            assert!(Rc::ptr_eq(&hidden, &first));
            assert!(matches!(panel.verb_controller(Some(7)), Err(crate::browser::control::Reply::Error("tab_missing", _))));
        });
        assert!(panel.update_in(cx, |panel, window, cx| panel.switch_tab(1, window, cx)));
        panel.read_with(cx, |panel, _| assert!(panel.controller().is_some_and(|ctl| Rc::ptr_eq(&ctl, &first)), "a aba 1 volta com o controlador dela"));
    }

    /// O download de uma aba que fechou ainda chega à lista pelo canal do painel, com o número dela.
    #[::gpui::test]
    fn a_download_reaches_the_list_after_its_tab_closed(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Ok(2));
        let sink = panel.read_with(cx, |panel, _| panel.download_sink(Rc::new(Cell::new(2))));
        let item = |state| model::Download { guid: "g1".into(), file: "nota.pdf".into(), url: "https://nfse.test/nota.pdf".into(),
            received: 4, total: Some(4), state };
        sink.send(item(model::DownloadState::InProgress));
        cx.run_until_parked();
        assert!(panel.update_in(cx, |panel, window, cx| panel.close_tab(2, window, cx)));
        let done = std::path::PathBuf::from("/tmp/nota.pdf");
        sink.send(item(model::DownloadState::Completed { path: done.clone() }));
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            let got: Vec<(TabId, model::DownloadState)> = panel.downloads.iter().map(|d| (d.tab, d.item.state.clone())).collect();
            assert_eq!(got, [(2, model::DownloadState::Completed { path: done.clone() })]);
            assert!(panel.downloads_unseen, "o fim marca o botão");
        });
    }

    /// A linha do download é da aba que baixou: outra aba carregando não a tira; outro documento na própria aba, sim.
    #[::gpui::test]
    fn the_download_line_follows_the_tab_that_downloaded(cx: &mut TestAppContext) {
        use crate::browser::Event;
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        panel.update(cx, |panel, _| panel.page.url = Some("https://one.test/".into()));
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Ok(2));
        let sink = panel.read_with(cx, |panel, _| panel.download_sink(Rc::new(Cell::new(1))));
        sink.send(model::Download { guid: "g1".into(), file: "nota.pdf".into(), url: "https://one.test/nota.pdf".into(),
            received: 1, total: Some(4), state: model::DownloadState::InProgress });
        cx.run_until_parked();
        let page = |url: &str| model::PageState { url: Some(url.into()), loading: false, ..Default::default() };
        panel.read_with(cx, |panel, _| assert_eq!(panel.download_line, Some(("g1".into(), 1, Some("https://one.test/".into())))));
        panel.update_in(cx, |panel, window, cx| panel.receive(2, Event::State(page("https://two.test/")), window, cx));
        panel.read_with(cx, |panel, _| assert!(panel.download_line.is_some(), "a ativa carregou outra página, a linha fica"));
        panel.update_in(cx, |panel, window, cx| panel.receive(1, Event::State(page("https://one.test/")), window, cx));
        panel.read_with(cx, |panel, _| assert!(panel.download_line.is_some(), "a aba que baixou continua no mesmo endereço"));
        panel.update_in(cx, |panel, window, cx| panel.receive(1, Event::State(page("https://one.test/outra")), window, cx));
        panel.read_with(cx, |panel, _| assert_eq!(panel.download_line, None, "outro documento na aba que baixou"));
    }

    /// O campo do `prompt` é um só: a aba que entra traz o texto sugerido dela, nunca o digitado na outra.
    #[::gpui::test]
    fn the_prompt_answer_does_not_cross_tabs(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        panel.update_in(cx, |panel, window, cx| {
            panel.page.dialog = Some(model::Dialog { kind: "prompt".into(), message: "nome?".into(), default: "sugerido".into() });
            panel.dialog_input.update(cx, |input, cx| input.set_value("digitado na 1", window, cx));
        });
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Ok(2));
        panel.read_with(cx, |panel, cx| assert_eq!(panel.dialog_input.read(cx).value().to_string(), "", "a aba nova não tem diálogo"));
        assert!(panel.update_in(cx, |panel, window, cx| panel.switch_tab(1, window, cx)));
        panel.read_with(cx, |panel, cx| assert_eq!(panel.dialog_input.read(cx).value().to_string(), "sugerido"));
    }

    /// Pausado pela pessoa, o agente não mexe na faixa; a lista ainda responde e, retomado, ele volta a mexer.
    #[::gpui::test]
    fn paused_the_agent_does_not_open_switch_or_close_tabs(cx: &mut TestAppContext) {
        use crate::browser::control::{PAUSED, Reply};
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Ok(2));
        panel.update(cx, |panel, cx| panel.pause(Pause::Asked, cx));
        for (verb, args) in [("tab-new", vec!["https://site.test/".to_owned()]), ("tab-switch", vec!["1".to_owned()]), ("tab-close", vec![])] {
            let reply = panel.update_in(cx, |panel, window, cx| panel.tab_verb(verb, &args, window, cx));
            assert!(matches!(reply, Reply::Error("browser_paused", ref text) if text == PAUSED), "{verb}");
        }
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.tabs.list().count(), 2, "nenhuma aba nova nem fechada");
            assert_eq!(panel.tabs.active(), Some(2), "a ativa não trocou");
        });
        assert!(matches!(panel.update_in(cx, |panel, window, cx| panel.tab_verb("tab-list", &[], window, cx)), Reply::Text(_)));
        panel.update(cx, |panel, cx| panel.resume(cx));
        assert!(matches!(panel.update_in(cx, |panel, window, cx| panel.tab_verb("tab-switch", &["1".to_owned()], window, cx)), Reply::Text(_)));
    }

    /// A aba que a página pediu e que ainda nasce guarda a vaga: a pessoa não a toma, e ela volta se a aba não nascer.
    #[::gpui::test]
    fn a_tab_the_page_is_still_opening_keeps_its_slot(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        for _ in 1..MAX_TABS - 1 { assert!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)).is_ok()); }
        let reservation = panel.read_with(cx, |panel, _| panel.room.reserve()).expect("a última vaga");
        assert!(panel.read_with(cx, |panel, _| panel.room.reserve()).is_none(), "uma vaga só");
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Err(()));
        drop(reservation);
        assert!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)).is_ok());
        assert!(panel.read_with(cx, |panel, _| panel.room.full()));
        assert!(panel.update_in(cx, |panel, window, cx| panel.close_tab(1, window, cx)));
        assert!(!panel.read_with(cx, |panel, _| panel.room.full()), "fechar devolve a vaga");
    }

    /// O espectador do celular fica registrado na troca de aba e recebe o endereço da aba que entrou.
    #[::gpui::test]
    fn switching_tabs_keeps_the_remote_viewer_and_sends_the_new_address(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let (viewer, frames) = relay::Viewer::pair(9);
        panel.update(cx, |panel, _| {
            panel.page.url = Some("https://one.test/".into());
            panel.take_viewer(viewer);
        });
        let navigated = |frames: &relay::ViewerStream| match frames.try_recv() {
            Ok(relay::ViewerEvent::Cdp { text, frame: None }) => serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            _ => panic!("esperava o endereço da aba que entrou"),
        };
        assert_eq!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)), Ok(2));
        assert_eq!(navigated(&frames), json!({"method": "Page.frameNavigated", "params": relay::navigated("")}));
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.viewer.borrow().as_ref().map(|v| v.id), Some(9), "o espectador continua o mesmo");
            assert_eq!(panel.relayed.get(), 2);
        });
        assert!(panel.update_in(cx, |panel, window, cx| panel.switch_tab(1, window, cx)));
        assert_eq!(navigated(&frames), json!({"method": "Page.frameNavigated", "params": relay::navigated("https://one.test/")}));
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.relayed.get(), 1);
            assert!(!frames.is_closed(), "a troca não desliga a tela remota");
        });
    }

    /// Fechar a ativa volta à que estava antes dela; fechar a última pede ao `Hangar` que feche o navegador.
    #[::gpui::test]
    fn closing_tabs_follows_the_previous_and_the_last_closes_the_browser(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let closed = Rc::new(Cell::new(false));
        let seen = closed.clone();
        cx.update(|_, cx| cx.subscribe(&panel, move |_, event: &PanelEvent, _| if let PanelEvent::Close { .. } = event { seen.set(true) }).detach());
        for _ in 0..2 { assert!(panel.update_in(cx, |panel, window, cx| panel.open_tab(None, By::User, window, cx)).is_ok()); }
        assert!(panel.update_in(cx, |panel, window, cx| panel.switch_tab(1, window, cx)));
        assert!(panel.update_in(cx, |panel, window, cx| panel.close_tab(1, window, cx)));
        panel.read_with(cx, |panel, _| assert_eq!(panel.tabs.active(), Some(3), "a anterior à 1 era a 3"));
        let reply = panel.update_in(cx, |panel, window, cx| panel.tab_verb("tab-list", &[], window, cx));
        assert!(matches!(reply, crate::browser::control::Reply::Text(t) if t == "  2  -  \n* 3  -  "));
        for id in [2, 3] { assert!(panel.update_in(cx, |panel, window, cx| panel.close_tab(id, window, cx))); }
        cx.run_until_parked();
        assert!(closed.get(), "a última aba fecha o navegador");
        panel.read_with(cx, |panel, _| assert_eq!(panel.tabs.active(), None));
    }

    #[::gpui::test]
    fn tab_verbs_follow_the_shell_contract(cx: &mut TestAppContext) {
        use crate::browser::control::Reply;
        cx.update(gpui_kit::init);
        cx.skip_drawing();
        let (panel, cx) = cx.add_window_view(|window, cx| BrowserPanel::new("proof::native".into(), window, cx));
        let mut run = |verb: &str, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            match panel.update_in(cx, |panel, window, cx| panel.tab_verb(verb, &args, window, cx)) {
                Reply::Text(text) => (None, text),
                Reply::Error(code, text) => (Some(code), text),
                Reply::Png(_) => panic!("verbo de aba não devolve imagem"),
            }
        };
        assert_eq!(run("tab-new", &[]), (Some("bad_request"), "erro: tab new precisa de uma url".into()));
        assert_eq!(run("tab-new", &["file:///etc/passwd"]), (Some("bad_request"), "erro: file:///etc/passwd nao e um endereco http(s)".into()));
        assert_eq!(run("tab-switch", &["dois"]), (Some("bad_request"), "erro: tab precisa do numero da aba (veja: hangar-preview tab list)".into()));
        assert_eq!(run("tab-switch", &["9"]), (Some("tab_missing"), "erro: a sessao proof::native nao tem a aba 9".into()));
        assert_eq!(run("tab-switch", &["1"]), (None, "ok: aba 1 ativa".into()));
        assert_eq!(run("tab-close", &["x"]), (Some("bad_request"), "erro: tab precisa do numero da aba (veja: hangar-preview tab list)".into()));
        assert_eq!(run("tab-close", &["4"]), (Some("tab_missing"), "erro: a sessao proof::native nao tem a aba 4".into()));
        assert_eq!(run("tab-close", &[]), (None, "ok: navegador fechado".into()));
        // Só o print diz de qual aba é: o `url` volta só o endereço em JSON, que o MCP e o hangar-preview leem.
        assert_eq!(tab_suffix("shot", 2, Some(2)).as_deref(), Some(" (aba 2 de 2)"));
        assert_eq!(tab_suffix("shot", 3, None).as_deref(), Some(" (aba 1 de 3)"));
        assert_eq!(tab_suffix("url", 2, Some(2)), None);
        assert_eq!(tab_suffix("shot", 1, Some(1)), None);
    }

    #[test]
    fn closed_browser_keys_skips_open_moving_and_renaming_sessions() {
        let gone = vec!["aberta".to_owned(), "trocando".to_owned(), "renomeando".to_owned(), "fechada".to_owned()];
        let keys = super::closed_browser_keys("http://127.0.0.1:8765", &gone, Some("aberta"), |n| n == "trocando" || n == "renomeando");
        assert_eq!(keys, vec!["http://127.0.0.1:8765::fechada".to_owned()]);
    }
}
