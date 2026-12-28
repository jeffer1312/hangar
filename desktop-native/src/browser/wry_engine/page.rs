//! Página da conversa no Windows: uma WebView2 própria, estacionada fora da área da janela, que o app pinta pelo
//! screencast (`paint_surface`) e dirige por CDP, como o Chromium sem janela do Linux.
use std::{cell::{Cell, RefCell}, future::Future, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::*;
use serde_json::{Value, json};
use wry::{NewWindowResponse, Rect, WebContext, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows, dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize}};

use super::{BROWSER_ARGS, Engine, SAME_TAB, Starter};

const DOCUMENT_LIMIT: Duration = Duration::from_secs(60);
use crate::browser::{Event, Pointer, cdp::Cdp, frames::Frames, keys::modifier_bits, model};

/// Fora da área do pai, que recorta a janela filha; longe demais estoura os 16 bits do WM_MOVE em DPI alto.
const PARKED_X: f64 = -3000.0;

pub(super) struct Page {
    pub(super) cdp: Rc<Cdp>,
    /// Exceções que a página lançou nesta vida do motor; o cartão manda a contagem ao diário.
    exceptions: Rc<Cell<u32>>,
    /// O documento da conversa ainda não assentou: o diálogo dele é respondido na hora (`model::loading_dialog_answer`).
    settling: Rc<Cell<bool>>,
    pub(super) frames: Arc<Frames>,
    placed: Cell<Option<(Size<Pixels>, f32)>>,
    cast: Rc<Cast>,
    pressed: Cell<bool>,
    zoom: Cell<f32>,
    /// O quadro tem limite de altura: da página alta só um trecho é desenhado.
    pub(super) slice: crate::browser::Slice,
    /// O zoom mudou e o próximo `place` agenda o reinício do screencast depois de assentar.
    zoomed: Cell<bool>,
    /// Contagem das colocações: o reinício agendado desiste se outra (clique da série ou resize) veio depois.
    zoom_turn: Rc<Cell<u64>>,
    executor: ForegroundExecutor,
    background: BackgroundExecutor,
    _acks: Task<()>,
}

/// Espera depois do último clique de zoom antes de reiniciar o screencast.
const ZOOM_SETTLE_MS: u64 = 120;

/// O que a página pintada mostra.
enum Shows { Document, Site(String), Assistant(crate::browser::AssistantSite) }

impl Starter {
    /// A página do assistente próprio, numa pasta só dela, que guarda o login. O microfone abre só para a origem
    /// configurada; a página e o app conversam por `window.hangarAssistant` (`assistant_script`).
    pub fn start_assistant(self, site: crate::browser::AssistantSite, events: async_channel::Sender<Event>) -> impl Future<Output = Result<Engine, String>> + use<> {
        let opened = self.open(Shows::Assistant(site.clone()), 1280., events);
        async move {
            let engine = opened?;
            let cdp = engine.page.as_ref().map(|page| page.cdp.clone()).ok_or("motor do assistente sem CDP")?;
            // Antes do endereço: o `ready` da página não pode sair sem ninguém ouvindo.
            cdp.call("Runtime.enable", json!({})).await?;
            cdp.call("Runtime.addBinding", json!({"name": "hangarHost"})).await?;
            let style = site.style();
            cdp.call("Emulation.setDefaultBackgroundColorOverride", style.backdrop()).await?;
            if let Some(media) = style.media() { cdp.call("Emulation.setEmulatedMedia", media).await?; }
            engine.load(&site.url);
            Ok(engine)
        }
    }

    /// Documento do agente posto direto na página. Sem `style.background` o fundo é transparente; com ele, opaco nessa cor.
    pub fn start_page(self, html: Rc<str>, width: f32, style: crate::browser::PageStyle, events: async_channel::Sender<Event>)
        -> impl Future<Output = Result<Engine, String>> + use<> {
        // O WebView2 nasce aqui, fora de qualquer empréstimo da App (ver `start`).
        let timers = self.background.clone();
        let opened = self.open(Shows::Document, width, events);
        async move {
            let engine = opened?;
            let (cdp, settling) = engine.page.as_ref().map(|page| (page.cdp.clone(), page.settling.clone())).ok_or("motor da pagina sem CDP")?;
            // Ponte do script da página (`window.hangarHost`, ver `theme.rs` do servidor): o documento inicial da WebView2
            // não tem `chrome.webview` nem roda script de inicialização, e o binding do CDP vale em qualquer documento.
            cdp.call("Runtime.enable", json!({})).await?;
            cdp.call("Runtime.addBinding", json!({"name": "hangarHost"})).await?;
            cdp.call("Emulation.setDefaultBackgroundColorOverride", style.backdrop()).await?;
            if let Some(media) = style.media() { cdp.call("Emulation.setEmulatedMedia", media).await?; }
            let tree = cdp.call("Page.getFrameTree", json!({})).await?;
            let frame = tree["frameTree"]["frame"]["id"].as_str().unwrap_or_default().to_owned();
            // Diálogo na carga já é respondido (`settling`); o teto largo é para a WebView2 que trava por outro motivo.
            let mut current = style;
            while let Some(media) = current.refresh_media(crate::theme::is_dark()) {
                cdp.call("Emulation.setEmulatedMedia", media).await?;
            }
            let content = cdp.call("Page.setDocumentContent", json!({"frameId": frame, "html": &*html}));
            match futures::future::select(std::pin::pin!(content), std::pin::pin!(timers.timer(DOCUMENT_LIMIT))).await {
                futures::future::Either::Left((done, _)) => { done?; }
                futures::future::Either::Right(_) => return Err("Page.setDocumentContent: a pagina nao respondeu".into()),
            }
            settling.set(false);
            Ok(engine)
        }
    }

    /// Site de verdade na conversa: o perfil do painel (cookies e login) e navegação livre dentro dele.
    pub fn start_url(self, url: String, events: async_channel::Sender<Event>) -> impl Future<Output = Result<Engine, String>> + use<> {
        std::future::ready(self.open(Shows::Site(url), 728., events))
    }

    fn open(self, shows: Shows, width: f32, events: async_channel::Sender<Event>) -> Result<Engine, String> {
        let site = !matches!(shows, Shows::Document);
        let microphone = match &shows { Shows::Assistant(site) => Some(site.origin.clone()), _ => None };
        let assistant = microphone.is_some();
        // Estado único da página: endereço do site e diálogo aberto saem juntos, um não apaga o outro.
        let state: Rc<RefCell<model::PageState>> = Rc::default();
        // O documento tem pasta própria, sem os cookies do painel.
        let mut context = WebContext::new(crate::appearance::dir().map(|dir| dir.join(if assistant { "assistant" } else if site { "browser" } else { "pages" })));
        // O assistente tem pasta só dele, então pode ter argumento a mais: a conversa abre pelo atalho, sem clique na página.
        let args = if assistant { format!("{BROWSER_ARGS} --autoplay-policy=no-user-gesture-required") } else { BROWSER_ARGS.to_owned() };
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_visible(false).with_focused(false).with_additional_browser_args(args).with_transparent(true)
            .with_bounds(Rect {
                position: LogicalPosition::new(PARKED_X, 0.0).into(),
                size: LogicalSize::new(width as f64, 600.0).into(),
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny);
        let builder = match shows {
            Shows::Site(url) => {
                let (loaded, page_state) = (events.clone(), state.clone());
                builder.with_initialization_script(SAME_TAB).with_url(url)
                    .with_navigation_handler(|url| model::allowed_request(&url))
                    // Endereço atual do site, para a faixa do cartão.
                    .with_on_page_load_handler(move |_, url| {
                        let mut page = page_state.borrow_mut();
                        page.url = Some(url);
                        super::send(&loaded, &page);
                    })
            }
            // O documento já chega pelo CDP: a página não navega para outro (link vai pela ponte).
            Shows::Document => builder.with_navigation_handler(|_| false),
            // O endereço entra depois, com o CDP ouvindo (`start_assistant`).
            Shows::Assistant(site) => {
                let (loaded, page_state, external) = (events.clone(), state.clone(), events.clone());
                builder.with_initialization_script(SAME_TAB)
                    .with_initialization_script(NO_SCREEN)
                    .with_initialization_script(crate::browser::assistant_script(&site, "window.hangarHost(m)"))
                    .with_navigation_handler(move |url| match model::external_url(&url) {
                        Some(app) => { let _ = external.try_send(Event::External(app)); false }
                        None => model::allowed_request(&url),
                    })
                    .with_on_page_load_handler(move |event, url| {
                        let mut page = page_state.borrow_mut();
                        (page.url, page.loading) = (Some(url), matches!(event, wry::PageLoadEvent::Started));
                        super::send(&loaded, &page);
                    })
            }
        };
        let view = builder.build_as_child(&self).map_err(|e| e.to_string())?;
        // Escondida de verdade (`SW_HIDE`) o WebView2 para de gerar quadros; estacionada visível, ninguém a vê.
        view.set_visible(true).map_err(|e| e.to_string())?;
        refuse_downloads(&view, &state, &events);
        if let Some(origin) = microphone { answer_permissions(&view, origin)?; }
        let cdp = Rc::new(Cdp::new(view.webview()));
        let (acks, pending) = async_channel::unbounded::<Value>();
        let frames = Frames::new(events.clone(), Box::new(move |id| { let _ = acks.try_send(id); }));
        let sink = frames.clone();
        cdp.on("Page.screencastFrame", move |params| sink.frame(params))?;
        if !site || assistant {
            let host = events.clone();
            cdp.on("Runtime.bindingCalled", move |params| {
                if params["name"] == "hangarHost" { let _ = host.try_send(Event::Host(params["payload"].as_str().unwrap_or("").to_owned())); }
            })?;
        }
        let exceptions = Rc::new(Cell::new(0u32));
        if !site {
            let count = exceptions.clone();
            cdp.on("Runtime.exceptionThrown", move |_| count.set(count.get().saturating_add(1)))?;
        }
        // A WebView2 está fora da tela: o diálogo vai à caixa do cartão, que o responde pelo CDP. Passam sozinhos o
        // `beforeunload` e o diálogo do documento da conversa que ainda não assentou, que seguraria o
        // `setDocumentContent` sem cartão onde aparecer: `alert` passa, `confirm` e `prompt` voltam cancelados.
        let settling = Rc::new(Cell::new(!site));
        for (event, open) in [("Page.javascriptDialogOpening", true), ("Page.javascriptDialogClosed", false)] {
            let (state, events, weak, settling) = (state.clone(), events.clone(), Rc::downgrade(&cdp), settling.clone());
            cdp.on(event, move |p| {
                let kind = p["type"].as_str().unwrap_or("");
                if open && (kind == "beforeunload" || settling.get()) {
                    if let Some(cdp) = weak.upgrade() { cdp.fire("Page.handleJavaScriptDialog", model::loading_dialog_answer(kind)); }
                    return;
                }
                let mut page = state.borrow_mut();
                page.dialog = open.then(|| model::Dialog {
                    kind: p["type"].as_str().unwrap_or("").to_owned(),
                    message: p["message"].as_str().unwrap_or("").chars().take(500).collect(),
                    default: p["defaultPrompt"].as_str().unwrap_or("").to_owned(),
                });
                super::send(&events, &page);
            })?;
        }
        let dead = Rc::new(Cell::new(false));
        {
            let (fell, state, events) = (dead.clone(), state.clone(), events.clone());
            cdp.on("Inspector.targetCrashed", move |_| {
                fell.set(true);
                let mut page = state.borrow_mut();
                (page.loading, page.dialog, page.error) = (false, None, Some(crate::i18n::tr("browser_err_crashed")));
                super::send(&events, &page);
            })?;
        }
        cdp.fire("Page.enable", json!({}));
        cdp.fire("Inspector.enable", json!({}));
        // Várias páginas abertas não disputam o foco: a página finge estar sempre focada.
        cdp.fire("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        // A confirmação volta ao WebView2 na thread da interface, dona dele.
        let weak = Rc::downgrade(&cdp);
        let acks = self.executor.spawn(async move {
            while let Ok(id) = pending.recv().await {
                let Some(cdp) = weak.upgrade() else { break };
                cdp.fire("Page.screencastFrameAck", json!({"sessionId": id}));
            }
        });
        let cast = Rc::new(Cast { cdp: cdp.clone(), executor: self.executor.clone(), visible: Cell::new(false), wanted: RefCell::default(),
            running: Cell::new(false), busy: Cell::new(false) });
        let page = Page { cdp, exceptions, settling, frames, placed: Cell::new(None), cast, pressed: Cell::new(false), zoom: Cell::new(1.), slice: Default::default(),
            zoomed: Cell::new(false), zoom_turn: Rc::default(), executor: self.executor.clone(), background: self.background.clone(), _acks: acks };
        Ok(Engine {
            view, _context: context, state, events, placed: Cell::new(None), asleep: Cell::new(false), dead,
            _watch: None, page: Some(page), requests: Rc::default(), downloads: Rc::default(),
        })
    }
}

impl Engine {
    /// Exceções da página da conversa desde que o motor nasceu; o painel não conta.
    pub fn page_exceptions(&self) -> u32 { self.page.as_ref().map_or(0, |page| page.exceptions.get()) }
}

impl Page {
    /// Chamado na pintura do cartão, a cada quadro visível.
    pub(super) fn place(&self, view: &wry::WebView, bounds: Bounds<Pixels>, window: &mut Window) {
        self.slice.whole();
        self.draw(view, bounds, false, window);
    }

    /// Página inteira num cartão de qualquer altura: o quadro tem no máximo `slice` px e acompanha a parte à vista.
    pub(super) fn place_card(&self, view: &wry::WebView, bounds: Bounds<Pixels>, slice: f32, window: &mut Window) {
        let height = f32::from(bounds.size.height);
        let slice = slice.min(height);
        let shown = self.frames.shown().map_or(0., |(_, top)| top);
        if let Some(script) = self.slice.follow(height, slice, shown, crate::browser::visible_part(bounds, window)) {
            self.cdp.fire("Runtime.evaluate", json!({"expression": script}));
        }
        self.draw(view, Bounds { size: gpui_kit::size(bounds.size.width, gpui_kit::px(slice)), ..bounds }, true, window);
    }

    fn draw(&self, view: &wry::WebView, bounds: Bounds<Pixels>, card: bool, window: &mut Window) {
        let scale = window.scale_factor();
        let frame_scale = crate::browser::frame_scale(scale);
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        // Device perdido leva a textura, e página parada não manda quadro novo: o screencast recomeça como num resize.
        if self.frames.lost() { self.placed.set(None); }
        let resized = self.placed.get() != Some((bounds.size, scale));
        let first = !self.cast.visible.replace(true);
        if first { self.frames.show(); }
        if resized || first {
            crate::browser::frames::trace(format_args!("cartão {w}x{h} (primeiro: {first}); screencast reiniciado"));
            self.placed.set(Some((bounds.size, scale)));
            // A densidade emulada pelo CDP não chega ao screencast da WebView2: quem desenha no dobro é a escala de
            // rasterização dela, com a janela no tamanho físico correspondente (a página continua vendo w×h de CSS).
            // Zoom da tela cheia: a WebView2 rasteriza mais denso no mesmo tamanho físico, e a página vê `w/zoom` de CSS.
            rasterize(view, frame_scale * self.zoom.get());
            let (pw, ph) = ((w * frame_scale).round().max(1.) as u32, (h * frame_scale).round().max(1.) as u32);
            if let Err(e) = view.set_bounds(Rect {
                // Toda à esquerda da área do pai, que recorta a janela filha.
                position: PhysicalPosition::new(-(pw as i32) - PARK_GAP, 0).into(),
                size: PhysicalSize::new(pw, ph).into(),
            }) { eprintln!("[pagina] tamanho da WebView2 nao aplicado: {e}"); }
            let screencast = json!({"format": "png", "maxWidth": pw, "maxHeight": ph, "everyNthFrame": 1});
            // Toda colocação nova avança a contagem: um reinício ainda esperando voltaria com o tamanho antigo.
            let turn = self.zoom_turn.get() + 1;
            self.zoom_turn.set(turn);
            self.cast.request(Some(screencast.clone()));
            if self.zoomed.replace(false) {
                // Página parada: o quadro do reinício pode sair antes da rasterização nova, e nenhum outro chega sozinho.
                // Reiniciar depois de assentar manda o do zoom final.
                let (cast, turns) = (self.cast.clone(), self.zoom_turn.clone());
                let timer = self.background.timer(Duration::from_millis(ZOOM_SETTLE_MS));
                self.executor.spawn(async move {
                    timer.await;
                    if turns.get() == turn && cast.visible.get() { cast.request(Some(screencast)); }
                }).detach();
            }
        }
        self.frames.seen();
        if let Some((texture, top)) = self.frames.shown() {
            let bounds = if card { self.slice.paint_at(bounds, top) } else { bounds };
            // A WebView2 desenha na densidade pedida: os pixels dão o tamanho lógico do quadro.
            let frame = (texture.width() as f32 / frame_scale, texture.height() as f32 / frame_scale);
            let bounds = crate::browser::frame_rect(bounds, frame, scale);
            window.paint_surface(bounds, texture);
        }
    }

    /// Zoom da página em tela cheia: o próximo `place` refaz a escala e o screencast. Quem chama pede o quadro novo
    /// (`cx.notify`), senão o `place` só vem na próxima pintura.
    pub(super) fn set_zoom(&self, zoom: f32) {
        let zoom = crate::browser::valid_zoom(zoom);
        if self.zoom.replace(zoom) == zoom { return; }
        self.placed.set(None);
        self.zoomed.set(true);
    }

    /// Fora da tela: sem screencast e sem a textura na GPU.
    pub(super) fn hide(&self) {
        if self.cast.visible.replace(false) { self.cast.request(None); }
        self.frames.hide();
    }

    /// O `clickCount` da soltura repete o do aperto: sem ele o Chromium não dispara `dblclick`.
    pub(super) fn mouse(&self, kind: Pointer, button: MouseButton, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        let at = crate::browser::unzoom(self.slice.local(at), self.zoom.get());
        let (x, y) = (f32::from(at.x) as f64, f32::from(at.y) as f64);
        let (name, bit) = match button { MouseButton::Right => ("right", 2), MouseButton::Middle => ("middle", 4), _ => ("left", 1) };
        let left = name == "left";
        let (kind, button, buttons, clicks) = match kind {
            Pointer::Down => {
                crate::browser::frames::trace(format_args!("clique enviado à página"));
                if left { self.pressed.set(true) }
                ("mousePressed", name, bit, clicks.max(1))
            }
            Pointer::Up => { if left { self.pressed.set(false) } ("mouseReleased", name, 0, clicks.max(1)) }
            Pointer::Move if self.pressed.get() => ("mouseMoved", "left", 1, 0),
            Pointer::Move => ("mouseMoved", "none", 0, 0),
        };
        self.cdp.fire("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "buttons": buttons,
            "clickCount": clicks, "modifiers": modifier_bits(modifiers)}));
    }

    /// `delta.y > 0` avança a página; quem chama já inverteu o sinal da GPUI.
    pub(super) fn scroll(&self, at: Point<Pixels>, delta: Point<Pixels>, modifiers: &Modifiers) {
        let (at, delta) = (crate::browser::unzoom(self.slice.local(at), self.zoom.get()), crate::browser::unzoom(delta, self.zoom.get()));
        self.cdp.fire("Input.dispatchMouseEvent", json!({
            "type": "mouseWheel", "x": f32::from(at.x), "y": f32::from(at.y),
            "deltaX": f32::from(delta.x), "deltaY": f32::from(delta.y), "button": "none", "modifiers": modifier_bits(modifiers),
        }));
    }
}

const PARK_GAP: i32 = 200;

/// O screencast da página: se ela está na tela e com que medida ele foi pedido. Parada e início saem de uma fila
/// só (`drive`), cada um esperando o anterior terminar: a WebView2 despacha os comandos na ordem, mas pode
/// processá-los fora dela, e uma parada atrasada derrubaria o início que veio depois.
struct Cast {
    cdp: Rc<Cdp>,
    executor: ForegroundExecutor,
    visible: Cell<bool>,
    /// Medida pedida e ainda não aplicada; a mais nova substitui a anterior.
    wanted: RefCell<Option<Value>>,
    running: Cell<bool>,
    busy: Cell<bool>,
}

impl Cast {
    /// Pede o screencast com essa medida, reiniciando o que estiver rodando. `None` só acorda a fila: a página saiu
    /// da tela e o screencast tem de parar.
    fn request(self: &Rc<Self>, screencast: Option<Value>) {
        if screencast.is_some() { *self.wanted.borrow_mut() = screencast; }
        if self.busy.replace(true) { return; }
        let cast = self.clone();
        self.executor.spawn(async move {
            cast.drive().await;
            cast.busy.set(false);
        }).detach();
    }

    async fn drive(&self) {
        loop {
            let next = self.wanted.borrow_mut().take();
            if next.is_none() && (self.visible.get() || !self.running.get()) { return; }
            // Reiniciar sem parar o anterior a WebView2 recusa ("The parameter is incorrect").
            if self.running.replace(false) && let Err(e) = self.cdp.call("Page.stopScreencast", json!({})).await {
                eprintln!("[pagina] parada do screencast falhou: {e}");
            }
            let Some(screencast) = next else { continue };
            // Pedido mais novo, ou página fora da tela, durante a espera: a volta seguinte resolve.
            if !self.visible.get() || self.wanted.borrow().is_some() { continue; }
            match self.cdp.call("Page.startScreencast", screencast).await {
                Ok(_) => self.running.set(true),
                Err(e) => eprintln!("[pagina] screencast nao iniciou: {e}"),
            }
        }
    }
}

/// A página da conversa não baixa nada. Sem recusar, o WebView2 baixaria sozinho, com a caixa dele fora da tela.
fn refuse_downloads(view: &wry::WebView, state: &Rc<RefCell<model::PageState>>, events: &async_channel::Sender<Event>) {
    use webview2_com::{DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2_4};
    use windows::core::Interface;
    let core = match view.webview().cast::<ICoreWebView2_4>() {
        Ok(core) => core,
        Err(e) => return eprintln!("[pagina] download sem recusa: {}", e.message()),
    };
    let (state, events) = (state.clone(), events.clone());
    let refuse = DownloadStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: thread da interface, dona do WebView2, dentro do evento que trouxe os argumentos.
        unsafe { args.SetCancel(true)?; args.SetHandled(true)?; }
        let path = super::read_text(|p| unsafe { args.ResultFilePath(p) });
        let file = std::path::Path::new(&path).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let text = crate::i18n::tr("browser_download_denied").replace("{file}", &file);
        let mut page = state.borrow_mut();
        page.notice = Some(text);
        page.notice_seq += 1;
        super::send(&events, &page);
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: thread da interface; o handler vive enquanto o WebView2 o segurar.
    if let Err(e) = unsafe { core.add_DownloadStarting(&refuse, &mut token) } { eprintln!("[pagina] download sem recusa: {}", e.message()); }
}

/// Todo documento do assistente nasce sem a captura de tela.
const NO_SCREEN: &str = "(()=>{if(typeof MediaDevices!=='undefined'&&'getDisplayMedia' in MediaDevices.prototype)Object.defineProperty(MediaDevices.prototype,'getDisplayMedia',{value:()=>Promise.reject(new DOMException('','NotAllowedError')),writable:false,configurable:false})})()";

/// Microfone para a origem do assistente, sem perguntar; para qualquer outra, e câmera e tela para todas, não. Sem o ouvinte
/// a WebView2 perguntaria numa caixa fora da tela: a página não abre.
fn answer_permissions(view: &wry::WebView, origin: String) -> Result<(), String> {
    use windows::core::Interface;
    use webview2_com::{PermissionRequestedEventHandler, ScreenCaptureStartingEventHandler, Microsoft::Web::WebView2::Win32::{ICoreWebView2_27, COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PERMISSION_STATE_DENY}};
    let answer = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
        // SAFETY: thread da interface, dona do WebView2, dentro do evento que trouxe os argumentos.
        unsafe { args.PermissionKind(&mut kind)?; }
        let asked = super::read_text(|p| unsafe { args.Uri(p) });
        let ours = url::Url::parse(&asked).is_ok_and(|u| u.origin().ascii_serialization() == origin);
        let state = match kind {
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE if ours => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE | COREWEBVIEW2_PERMISSION_KIND_CAMERA => COREWEBVIEW2_PERMISSION_STATE_DENY,
            _ => return Ok(()),
        };
        // SAFETY: idem.
        unsafe { args.SetState(state) }
    }));
    let mut token = 0i64;
    // SAFETY: thread da interface; o handler vive enquanto o WebView2 o segurar.
    unsafe { view.webview().add_PermissionRequested(&answer, &mut token) }.map_err(|e| format!("permissao do microfone sem ouvinte: {}", e.message()))?;
    let refuse = ScreenCaptureStartingEventHandler::create(Box::new(|_, args| match args {
        // SAFETY: thread da interface, dentro do evento que trouxe os argumentos.
        Some(args) => unsafe { args.SetCancel(true) },
        None => Ok(()),
    }));
    // No runtime antigo, sem esta interface, quem recusa é só o `NO_SCREEN`.
    if let Ok(core) = view.webview().cast::<ICoreWebView2_27>() {
        // SAFETY: thread da interface; o handler vive enquanto o WebView2 o segurar.
        if let Err(e) = unsafe { core.add_ScreenCaptureStarting(&refuse, &mut token) } { crate::log_line(&format!("assistant: screen capture not refused: {}", e.message())); }
    }
    Ok(())
}

/// Escala fixa: a WebView2 não segue o monitor, que a página está fora dele.
fn rasterize(view: &wry::WebView, scale: f32) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller3;
    use windows::core::Interface;
    let result = view.controller().cast::<ICoreWebView2Controller3>().and_then(|c| unsafe {
        c.SetShouldDetectMonitorScaleChanges(false)?;
        c.SetRasterizationScale(scale as f64)
    });
    if let Err(e) = result { eprintln!("[pagina] escala da WebView2 nao aplicada: {}", e.message()); }
}
