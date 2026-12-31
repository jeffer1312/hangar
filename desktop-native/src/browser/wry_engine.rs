//! WebView2 (Windows) / WKWebView (macOS) como janela filha da janela GPUI. A entrada chega direto nela.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
#[cfg(target_os = "windows")]
use std::{collections::VecDeque, rc::Weak};

use gpui_kit::*;
use wry::{
    NewWindowResponse, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize},
    raw_window_handle::{self, HasWindowHandle},
};

use super::{DownloadSink, Event, Pointer, TabKey, model};

pub struct Engine {
    view: WebView,
    // Declarado depois do `view` para cair depois dele: o contexto guarda a pasta de dados em uso.
    _context: WebContext,
    state: Rc<RefCell<model::PageState>>,
    events: async_channel::Sender<Event>,
    /// Área onde a janela filha está; `None` = escondida. Evita chamada nativa a cada quadro.
    placed: Cell<Option<Bounds<Pixels>>>,
    /// A página caiu (`Inspector.targetCrashed`): o painel refaz o motor no próximo `go`.
    dead: Rc<Cell<bool>>,
    /// CDP que segura os ouvintes do motor (queda); os ouvintes morrem com ele.
    #[cfg(target_os = "windows")]
    _watch: Option<Rc<super::cdp::Cdp>>,
    /// Escondida de verdade por estar parada (ver `sleep`).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    asleep: Cell<bool>,
    /// Página da conversa: WebView2 estacionada pintada pelo app, com entrada por CDP. `None` é o painel.
    #[cfg(target_os = "windows")]
    page: Option<page::Page>,
    /// Janelas novas pedidas por esta página, uma por `Event::NewTab`, na ordem: o painel as tira com `take_tab_request`.
    #[cfg(target_os = "windows")]
    requests: Rc<RefCell<VecDeque<TabRequest>>>,
    /// Downloads em andamento do painel inteiro, pelo guid gerado aqui (a lista é do `Starter`): o Cancelar chega a
    /// eles por qualquer aba, mesmo depois que a que baixava fechou.
    #[cfg(target_os = "windows")]
    downloads: Downloads,
}

#[cfg(target_os = "windows")]
type DownloadMap = RefCell<std::collections::HashMap<String, webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation>>;
#[cfg(target_os = "windows")]
type Downloads = Rc<DownloadMap>;

/// O que aconteceu com uma janela nova pedida pela página, na ordem dos `Event::NewTab` da aba que pediu.
#[cfg(target_os = "windows")]
pub enum TabRequest {
    /// A aba nova, com a página já a caminho, o canal próprio dela, a célula do número que ela vai ter na faixa (os
    /// downloads dela já a usam) e a vaga reservada até ela entrar.
    Opened { engine: Engine, events: async_channel::Receiver<Event>, tab: Rc<Cell<super::tabs::TabId>>, reservation: super::Reservation },
    /// A faixa do painel está cheia, contando as abas a caminho: o endereço abriu na aba que pediu.
    Full,
    /// A WebView2 nova não nasceu: o endereço abriu na aba que pediu.
    Failed(String),
}

/// Clique e tecla de verdade na página vão ao painel, que pausa o agente se ele estiver agindo. Script de
/// inicialização vale desde o primeiro documento; o binding do CDP chegava tarde para ele.
/// O Esc também vai à parte: a escolha de elemento do painel se cancela com ele.
const USER_INPUT: &str = "(()=>{const f=e=>{if(!e.isTrusted||!window.ipc)return;window.ipc.postMessage('hangar-user');if(e.type==='keydown'&&e.key==='Escape')window.ipc.postMessage('hangar-escape')};addEventListener('pointerdown',f,true);addEventListener('keydown',f,true)})()";

/// Atalhos de abas com o foco na página: a GPUI não vê a tecla dentro da janela filha. O `preventDefault` tira a tecla
/// da página, que também a trataria.
#[cfg(target_os = "windows")]
const TAB_KEYS: &str = "(()=>{const k={t:'new',w:'close'};addEventListener('keydown',e=>{if(!e.isTrusted||!window.ipc||!e.ctrlKey||e.altKey||e.metaKey)return;const l=e.key.toLowerCase();const t=e.key==='Tab'?(e.shiftKey?'prev':'next'):(!e.shiftKey&&k[l]);if(!t)return;e.preventDefault();e.stopPropagation();window.ipc.postMessage('hangar-tab-'+t)},true)})()";

/// Link com `target=_blank` e `window.open` abrem nesta página: o site na conversa e o painel do macOS têm uma aba só.
const SAME_TAB: &str = "(()=>{addEventListener('click',e=>{const a=e.target&&e.target.closest&&e.target.closest('a[target]');if(a&&a.target!=='_self'&&a.target!=='_top'&&a.target!=='_parent')a.target='_self'},true);const o=window.open;window.open=function(u){if(u){location.href=u;return window}return o.apply(this,arguments)}})()";

/// Os três primeiros são os padrões do wry, que somem quando se passa argumentos. Todo WebView2 de uma mesma pasta
/// precisa nascer com os mesmos.
#[cfg(target_os = "windows")]
const BROWSER_ARGS: &str = concat!(
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion ",
    "--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows");

fn send(events: &async_channel::Sender<Event>, state: &model::PageState) {
    let _ = events.try_send(Event::State(state.clone()));
}

/// Janela pai guardada sem o empréstimo da `Window` da GPUI, para o motor nascer fora dele. O painel guarda o seu e
/// abre por ele todas as abas: é por ele que a página sabe se ainda cabe uma janela nova.
#[derive(Clone)]
pub struct Starter {
    parent: raw_window_handle::RawWindowHandle,
    /// Confirmações de quadro da página da conversa, que voltam ao WebView2 na thread da interface.
    #[cfg(target_os = "windows")]
    executor: ForegroundExecutor,
    /// Prazos da página da conversa (o reinício do screencast depois do zoom).
    #[cfg(target_os = "windows")]
    background: BackgroundExecutor,
    /// Vagas da faixa do painel (`with_room`): a janela nova pedida pela página só nasce com vaga reservada.
    #[cfg(target_os = "windows")]
    room: super::TabRoom,
    /// Downloads em andamento de todas as abas abertas por este `Starter`.
    #[cfg(target_os = "windows")]
    downloads: Downloads,
}

/// Ambiente da página que pediu a janela nova: a aba nascida dela tem de usar o mesmo.
#[cfg(target_os = "windows")]
type Opener = Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment>;
#[cfg(not(target_os = "windows"))]
type Opener = ();

impl HasWindowHandle for Starter {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: a janela GPUI dura mais que o motor: o painel que o cria e o guarda vive nela.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.parent) })
    }
}

impl Engine {
    pub fn available() -> Result<(), String> { Ok(()) }

    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
    pub fn prepare(window: &Window, cx: &App) -> Result<Starter, String> {
        // Caminho completo: a `Window` tem um `window_handle()` próprio, que devolve o identificador da GPUI.
        #[cfg(target_os = "windows")]
        super::downloads::sweep_staging();
        Ok(Starter {
            parent: HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?.as_raw(),
            #[cfg(target_os = "windows")]
            executor: cx.foreground_executor().clone(),
            #[cfg(target_os = "windows")]
            background: cx.background_executor().clone(),
            #[cfg(target_os = "windows")]
            room: super::TabRoom::default(),
            #[cfg(target_os = "windows")]
            downloads: Rc::default(),
        })
    }
}

impl Starter {
    /// As vagas da faixa do painel que guarda este `Starter`: o painel as conta, e a página as consulta ao pedir janela.
    #[cfg(target_os = "windows")]
    pub fn with_room(mut self, room: super::TabRoom) -> Self {
        self.room = room;
        self
    }

    /// No Windows o WebView2 roda um laço de mensagens aninhado até o controle ficar pronto, e a GPUI executa outras
    /// tarefas dentro dele: chamar fora de qualquer empréstimo da App, senão elas entram em pânico. Os downloads da
    /// página vão a `downloads` (Windows).
    pub fn start(&self, events: async_channel::Sender<Event>, downloads: DownloadSink) -> Result<Engine, String> {
        self.build(events, downloads, Opener::default())
    }

    /// A página do assistente próprio como janela filha, com o microfone só para a origem configurada. O wry não diz quem
    /// pediu: vale a página à vista, e o quadro de outra origem perde o `getUserMedia` antes de qualquer script dele.
    #[cfg(target_os = "macos")]
    pub fn start_assistant(self, site: super::AssistantSite, events: async_channel::Sender<Event>) -> impl std::future::Future<Output = Result<Engine, String>> + use<> {
        std::future::ready(self.open_assistant(site, events))
    }

    #[cfg(target_os = "macos")]
    fn open_assistant(self, site: super::AssistantSite, events: async_channel::Sender<Event>) -> Result<Engine, String> {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        use wry::WebViewBuilderExtDarwin;
        const MESSAGE: &str = "hangar-assistant:";
        /// Armazenamento próprio, dividido só entre a aba e a faixa. Antes do macOS 14 o sistema não tem mais de um, e o
        /// login do painel vale aqui também.
        const STORE: [u8; 16] = *b"hangar-assistant";
        let mut context = WebContext::new(None);
        let state = Rc::new(RefCell::new(model::PageState::default()));
        let trusted = Arc::new(AtomicBool::new(false));
        let (on_load, on_ipc, external) = ((state.clone(), events.clone(), trusted.clone(), site.origin.clone()), events.clone(), events.clone());
        let view = WebViewBuilder::new_with_web_context(&mut context).with_visible(false).with_focused(false).with_transparent(site.transparent)
            .with_data_store_identifier(STORE).with_initialization_script_for_main_only(super::foreign_guard(&site.origin), false)
            .with_initialization_script(USER_INPUT).with_initialization_script(SAME_TAB)
            .with_initialization_script(super::assistant_script(&site, &format!("window.ipc.postMessage('{MESSAGE}'+m)")))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |req| {
                let event = match req.body().as_str() {
                    "hangar-escape" => Event::Escape,
                    body => match body.strip_prefix(MESSAGE) { Some(message) => Event::Host(message.to_owned()), None => return },
                };
                let _ = on_ipc.try_send(event);
            })
            .with_permission_handler(move |kind| match kind {
                wry::PermissionKind::Microphone if trusted.load(Ordering::Relaxed) => wry::PermissionResponse::Allow,
                wry::PermissionKind::Microphone | wry::PermissionKind::Camera | wry::PermissionKind::DisplayCapture => wry::PermissionResponse::Deny,
                _ => wry::PermissionResponse::Default,
            })
            .with_navigation_handler(move |url| match model::external_url(&url) {
                Some(app) => { let _ = external.try_send(Event::External(app)); false }
                None => model::allowed_request(&url),
            })
            .with_on_page_load_handler(move |event, url| {
                let (state, events, trusted, origin) = &on_load;
                trusted.store(url::Url::parse(&url).is_ok_and(|u| u.origin().ascii_serialization() == *origin), Ordering::Relaxed);
                let mut page = state.borrow_mut();
                (page.url, page.loading, page.error) = (Some(url), matches!(event, PageLoadEvent::Started), None);
                send(events, &page);
            })
            .with_url(&site.url).build_as_child(&self).map_err(|e| e.to_string())?;
        Ok(Engine { view, _context: context, state, events, placed: Cell::new(None), asleep: Cell::new(false), dead: Rc::default() })
    }

    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
    fn build(&self, events: async_channel::Sender<Event>, downloads: DownloadSink, opener: Opener) -> Result<Engine, String> {
        // Cookies e logins ficam ao lado das configurações do app. O macOS ignora a pasta e usa o armazenamento do app.
        let mut context = WebContext::new(crate::appearance::dir().map(|dir| dir.join("browser")));
        let state = Rc::new(RefCell::new(model::PageState::default()));
        let (on_load, on_title, on_ipc) = ((state.clone(), events.clone()), (state.clone(), events.clone()), events.clone());
        let builder = WebViewBuilder::new_with_web_context(&mut context).with_visible(false)
            .with_initialization_script(USER_INPUT)
            .with_ipc_handler(move |req| match req.body().as_str() {
                "hangar-user" => { let _ = on_ipc.try_send(Event::UserInput); }
                "hangar-escape" => { let _ = on_ipc.try_send(Event::Escape); }
                "hangar-tab-new" => { let _ = on_ipc.try_send(Event::TabKey(TabKey::New)); }
                "hangar-tab-close" => { let _ = on_ipc.try_send(Event::TabKey(TabKey::Close)); }
                "hangar-tab-next" => { let _ = on_ipc.try_send(Event::TabKey(TabKey::Next)); }
                "hangar-tab-prev" => { let _ = on_ipc.try_send(Event::TabKey(TabKey::Previous)); }
                _ => {}
            });
        #[cfg(target_os = "windows")]
        let requests: Rc<RefCell<VecDeque<TabRequest>>> = Rc::default();
        // Estacionada visível fora da tela (ver `park`): nascer com foco roubaria o teclado da janela do app.
        // O agente dirige a página com o app em segundo plano ou com ela estacionada: sem estes, o WebView2 a dá por
        // encoberta e congela os timers (eval e url estouravam o prazo até um clique no app).
        #[cfg(target_os = "windows")]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            let builder = builder.with_focused(false).with_additional_browser_args(BROWSER_ARGS).with_initialization_script(TAB_KEYS);
            let builder = match opener { Some(environment) => builder.with_environment(environment), None => builder };
            // Link `_blank` e `window.open` viram aba criada aqui: a página que abriu continua com o `window.opener`
            // e com a janela que o `window.open` devolveu, de que o login em popup precisa.
            let (starter, weak, events, sink) = (self.clone(), Rc::downgrade(&requests), events.clone(), downloads.clone());
            builder.with_new_window_req_handler(move |url, features| starter.new_tab(url, features, &weak, &events, &sink))
        };
        #[cfg(not(target_os = "windows"))]
        let builder = builder.with_initialization_script(SAME_TAB)
            // O que escapar do SAME_TAB (página que abre janela sem ser por link nem `window.open`) não abre.
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny);
        let external = events.clone();
        let view = builder
            // Bloqueio sem aviso: o handler só recebe a URL e não distingue o quadro principal de um iframe. Endereço de app
            // da máquina (`slack:`, `mailto:`) vai ao sistema, e a página fica onde está.
            .with_navigation_handler(move |url| match model::external_url(&url) {
                Some(app) => { let _ = external.try_send(Event::External(app)); false }
                None => model::allowed_request(&url),
            })
            .with_on_page_load_handler(move |event, url| {
                let mut page = on_load.0.borrow_mut();
                page.url = Some(url);
                page.loading = matches!(event, PageLoadEvent::Started);
                page.error = None;
                // No Windows o histórico vem do CDP (`history`); no macOS o wry não o expõe, e os dois ficam ligados.
                #[cfg(not(target_os = "windows"))]
                if !page.loading {
                    page.can_back = true;
                    page.can_forward = true;
                }
                send(&on_load.1, &page);
            })
            .with_document_title_changed_handler(move |title| {
                let mut page = on_title.0.borrow_mut();
                page.title = title;
                send(&on_title.1, &page);
            })
            .build_as_child(self)
            .map_err(|e| e.to_string())?;
        let dead = Rc::new(Cell::new(false));
        #[cfg(target_os = "windows")]
        let on_spa = (state.clone(), events.clone());
        #[cfg(target_os = "windows")]
        let on_native = (state.clone(), events.clone());
        #[cfg(target_os = "windows")]
        let watch = {
            use wry::WebViewExtWindows;
            let cdp = Rc::new(super::cdp::Cdp::new(view.webview()));
            let (dead, state, events) = (dead.clone(), state.clone(), events.clone());
            let listened = cdp.on("Inspector.targetCrashed", move |_| {
                dead.set(true);
                let mut page = state.borrow_mut();
                (page.loading, page.error, page.dialog) = (false, Some(crate::i18n::tr("browser_err_crashed")), None);
                send(&events, &page);
            });
            // Navegação dentro do documento (SPA, âncora) não passa pelo `on_page_load`: sem isto a barra e o voltar ficavam
            // na página anterior.
            let (state, events) = (on_spa.0, on_spa.1);
            let within = cdp.on("Page.navigatedWithinDocument", move |p| {
                let Some(url) = p["url"].as_str() else { return };
                let mut page = state.borrow_mut();
                page.url = Some(url.to_owned());
                send(&events, &page);
            });
            if let Err(e) = within { eprintln!("[nav] navegacao dentro da pagina sem ouvinte: {e}"); }
            // O diálogo é o nativo do WebView2 (a pessoa o responde ali); o agente o vê e responde pelo CDP. Segurar o
            // diálogo por `GetDeferral` travava a página quando um iframe de outro processo abria o seu. Só o
            // `beforeunload` passa sozinho: sem isso o `goto` do agente parava num "Sair do site?" que ele não vê.
            for (event, open) in [("Page.javascriptDialogOpening", true), ("Page.javascriptDialogClosed", false)] {
                let (state, events, weak) = (on_native.0.clone(), on_native.1.clone(), Rc::downgrade(&cdp));
                let listened = cdp.on(event, move |p| {
                    if open && p["type"].as_str() == Some("beforeunload") {
                        if let Some(cdp) = weak.upgrade() {
                            cdp.fire("Page.handleJavaScriptDialog", serde_json::json!({"accept": true}));
                        }
                        return;
                    }
                    let mut page = state.borrow_mut();
                    page.dialog = open.then(|| model::Dialog {
                        kind: p["type"].as_str().unwrap_or("").to_owned(),
                        message: p["message"].as_str().unwrap_or("").chars().take(500).collect(),
                        default: p["defaultPrompt"].as_str().unwrap_or("").to_owned(),
                    });
                    send(&events, &page);
                });
                if let Err(e) = listened { eprintln!("[nav] dialogo sem ouvinte ({event}): {e}"); }
            }
            watch_native(&view, &on_native.0, &on_native.1);
            watch_close(&view, &on_native.1);
            watch_downloads(&view, &downloads, &self.downloads);
            if let Err(e) = listened { eprintln!("[nav] queda da pagina sem ouvinte: {e}"); }
            cdp.fire("Page.enable", serde_json::json!({}));
            cdp.fire("Inspector.enable", serde_json::json!({}));
            Some(cdp)
        };
        let engine = Engine {
            view, _context: context, state, events, placed: Cell::new(None), asleep: Cell::new(false), dead,
            #[cfg(target_os = "windows")] _watch: watch,
            #[cfg(target_os = "windows")] page: None,
            #[cfg(target_os = "windows")] requests,
            #[cfg(target_os = "windows")] downloads: self.downloads.clone(),
        };
        #[cfg(target_os = "windows")]
        engine.park();
        Ok(engine)
    }
}

#[cfg(target_os = "windows")]
impl Starter {
    /// Janela nova pedida pela página. O wry a despacha pela fila de mensagens da thread da interface, fora da vez da
    /// GPUI: nada aqui toca a App, o painel sabe pelo canal da aba que pediu e tira o resultado dela.
    /// A vaga é reservada antes do `build`: ele roda um laço de mensagens aninhado, e um segundo `window.open` que chegue
    /// nele já vê esta aba contada.
    fn new_tab(&self, url: String, features: wry::NewWindowFeatures, requests: &Weak<RefCell<VecDeque<TabRequest>>>,
        events: &async_channel::Sender<Event>, downloads: &DownloadSink) -> NewWindowResponse {
        // `window.open('slack://…')` e link `_blank` para app da máquina: nenhuma aba nasce, o sistema abre.
        if let Some(app) = model::external_url(&url) {
            let _ = events.try_send(Event::External(app));
            return NewWindowResponse::Deny;
        }
        let Some(requests) = requests.upgrade() else { return NewWindowResponse::Deny };
        let (response, request) = match self.room.reserve() {
            None => (NewWindowResponse::Deny, TabRequest::Full),
            Some(reservation) => {
                let (sender, receiver) = async_channel::unbounded();
                let tab = Rc::new(Cell::new(0));
                match self.build(sender, downloads.for_tab(tab.clone()), Some(features.opener.environment.clone())) {
                    Ok(engine) => {
                        use wry::WebViewExtWindows;
                        let webview = engine.view.webview();
                        (NewWindowResponse::Create { webview }, TabRequest::Opened { engine, events: receiver, tab, reservation })
                    }
                    Err(e) => {
                        eprintln!("[nav] aba nova nao nasceu: {e}");
                        (NewWindowResponse::Deny, TabRequest::Failed(e))
                    }
                }
            }
        };
        // Sem aba nova o endereço abre na que pediu, como antes das abas. `window.open()` vazio não tem para onde ir.
        if matches!(response, NewWindowResponse::Deny) && !matches!(url.as_str(), "" | "about:blank") {
            // SAFETY: thread da interface, dona do WebView2; o wry já saiu do evento que pediu a janela.
            if let Err(e) = unsafe { features.opener.webview.Navigate(&windows::core::HSTRING::from(url.as_str())) } {
                eprintln!("[nav] endereco da janela nova nao abriu na aba: {}", e.message());
            }
        }
        requests.borrow_mut().push_back(request);
        let _ = events.try_send(Event::NewTab(super::NewTab { url }));
        response
    }
}

/// Início de navegação pelo próprio WebView2: o `Started` do wry só chega com a resposta, e sem isto a página lenta
/// nunca mostrava o Parar nem o endereço pedido.
#[cfg(target_os = "windows")]
fn watch_native(view: &WebView, state: &Rc<RefCell<model::PageState>>, events: &async_channel::Sender<Event>) {
    use webview2_com::{NavigationStartingEventHandler, take_pwstr};
    use wry::WebViewExtWindows;
    let core = view.webview();
    let (st, ev) = (state.clone(), events.clone());
    let starting = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        // O handler do wry roda antes e cancela endereço bloqueado: aí não há carga para mostrar.
        let mut cancel = windows::core::BOOL::default();
        let mut uri = windows::core::PWSTR::null();
        if let Some(args) = &args { unsafe { args.Cancel(&mut cancel)?; args.Uri(&mut uri)?; } }
        // SAFETY: o WebView2 aloca o endereço; `take_pwstr` o libera.
        let uri = if uri.is_null() { String::new() } else { take_pwstr(uri) };
        if cancel.as_bool() { return Ok(()); }
        let mut page = st.borrow_mut();
        // O endereço pedido já na barra: o estado anterior ainda tinha o da página que está saindo.
        if !uri.is_empty() { page.url = Some(uri); }
        page.loading = true;
        page.dialog = None;
        send(&ev, &page);
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: thread da interface; o handler vive enquanto o WebView2 o segurar.
    if let Err(e) = unsafe { core.add_NavigationStarting(&starting, &mut token) } { eprintln!("[nav] inicio de navegacao sem ouvinte: {}", e.message()); }
}

/// A página pediu para fechar (`window.close()` do popup de login que terminou, a aba vazia de um link que virou
/// download). O wry já destrói a janela da WebView nesse aviso; sem isto a aba ficava morta na faixa.
#[cfg(target_os = "windows")]
fn watch_close(view: &WebView, events: &async_channel::Sender<Event>) {
    use webview2_com::WindowCloseRequestedEventHandler;
    use wry::WebViewExtWindows;
    let events = events.clone();
    let closed = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
        let _ = events.try_send(Event::Closed);
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: thread da interface; o handler vive enquanto o WebView2 o segurar.
    if let Err(e) = unsafe { view.webview().add_WindowCloseRequested(&closed, &mut token) } {
        eprintln!("[nav] fechamento pela pagina sem ouvinte: {}", e.message());
    }
}

/// Andamento mandado ao painel no máximo a cada este tanto: o WebView2 avisa a cada pedaço recebido.
#[cfg(target_os = "windows")]
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_millis(200);

/// Texto devolvido pelo WebView2 num `PWSTR` de saída; vazio se a leitura falhou.
#[cfg(target_os = "windows")]
fn read_text(read: impl FnOnce(*mut windows::core::PWSTR) -> windows::core::Result<()>) -> String {
    let mut text = windows::core::PWSTR::null();
    if read(&raw mut text).is_err() || text.is_null() { return String::new(); }
    // SAFETY: o WebView2 aloca a string; `take_pwstr` a libera.
    webview2_com::take_pwstr(text)
}

/// Download pelo ouvinte cru do WebView2. O do wry vem ligado por padrão e roda antes, só confirmando o caminho que o
/// WebView2 sugeriu; este roda depois e o troca pelo da pasta de preparo (`downloads::staging_dirs`, a mesma do Linux).
/// O nome final, limpo e único, só é reservado no fim (`downloads::settle`), e o andamento vai ao canal do painel
/// (`sink`), que sobrevive à aba. Sem o ouvinte, o download segue o caminho padrão do WebView2, fora da lista: é falha
/// de acompanhamento, que vai só ao log, sem aviso na tela.
#[cfg(target_os = "windows")]
fn watch_downloads(view: &WebView, sink: &DownloadSink, downloads: &Downloads) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use webview2_com::{DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2_4};
    use windows::core::Interface;
    use wry::WebViewExtWindows;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let unwatched = |e: &windows::core::Error| crate::log_line(&format!("[nav] download_unwatched: download sem ouvinte: {}", e.message()));
    let core = match view.webview().cast::<ICoreWebView2_4>() {
        Ok(core) => core,
        Err(e) => return unwatched(&e),
    };
    let (sink, downloads) = (sink.clone(), downloads.clone());
    let starting = DownloadStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: thread da interface, dona do WebView2, dentro do evento que trouxe os argumentos.
        let operation = unsafe { args.DownloadOperation()? };
        let suggested = read_text(|p| unsafe { args.ResultFilePath(p) });
        let url = read_text(|p| unsafe { operation.Uri(p) });
        let mut total = 0i64;
        // SAFETY: idem.
        let total = unsafe { operation.TotalBytesToReceive(&mut total) }.ok().and_then(|()| u64::try_from(total).ok());
        let guid = format!("w{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let name = super::downloads::clean_name(std::path::Path::new(&suggested).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()).as_str());
        let download = model::Download { guid: guid.clone(), file: name, url, received: 0, total, state: model::DownloadState::InProgress };
        // Sem a pasta de preparo, ou sem o WebView2 aceitar o caminho dela, o download seguiria para fora dela sem
        // ninguém acompanhar: cancela, e a aba mostra a falha.
        let refuse = |mut download: model::Download, reason: String, partial: Option<&std::path::Path>| {
            // SAFETY: idem.
            let _ = unsafe { args.SetCancel(true).and_then(|()| args.SetHandled(true)) };
            if let Some(partial) = partial { let _ = std::fs::remove_file(partial); }
            crate::log_line(&format!("[nav] download {} negado: {reason}", download.guid));
            download.state = model::DownloadState::Failed { reason };
            sink.send(download);
        };
        let (dest, staging) = match super::downloads::staging_dirs() {
            Ok(dirs) => dirs,
            Err(e) => { refuse(download, e.to_string(), None); return Ok(()); }
        };
        let partial = staging.join(&guid);
        // SAFETY: idem.
        let taken = unsafe {
            args.SetResultFilePath(&windows::core::HSTRING::from(partial.as_path())).and_then(|()| args.SetHandled(true))
        };
        if let Err(e) = taken { refuse(download, e.message().to_string(), Some(partial.as_path())); return Ok(()); }
        sink.send(download.clone());
        // Sem o ouvinte do fim a operação já foi cancelada e a falha avisada: não entra no mapa, que só o fim esvazia.
        if follow_download(&operation, download, partial, dest, &sink, Rc::downgrade(&downloads)) {
            downloads.borrow_mut().insert(guid, operation);
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: thread da interface; o handler vive enquanto o WebView2 o segurar.
    if let Err(e) = unsafe { core.add_DownloadStarting(&starting, &mut token) } { unwatched(&e); }
}

/// Bytes e fim de um download. No fim o arquivo sai do preparo para um nome livre em `dest`; cancelado ou falho, o de
/// preparo some. O fim fica gravado: um aviso de bytes atrasado não reabre a linha como "baixando". Devolve se o fim é
/// acompanhado; sem isso a operação já foi cancelada e a falha, avisada.
#[cfg(target_os = "windows")]
fn follow_download(operation: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation, download: model::Download,
    partial: std::path::PathBuf, dest: std::path::PathBuf, sink: &DownloadSink, downloads: Weak<DownloadMap>) -> bool {
    use webview2_com::{BytesReceivedChangedEventHandler, StateChangedEventHandler, Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED, COREWEBVIEW2_DOWNLOAD_STATE,
        COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED}};
    let (guid, unfollowed, leftover) = (download.guid.clone(), download.clone(), partial.clone());
    let current = Rc::new(RefCell::new((download, std::time::Instant::now())));
    let (shared, sender) = (current.clone(), sink.clone());
    let bytes = BytesReceivedChangedEventHandler::create(Box::new(move |operation, _| {
        let Some(operation) = operation else { return Ok(()) };
        let mut current = shared.borrow_mut();
        if current.0.state != model::DownloadState::InProgress { return Ok(()); }
        let (mut received, mut total) = (0i64, 0i64);
        // SAFETY: thread da interface, dentro do evento da operação.
        unsafe { operation.BytesReceived(&mut received)?; operation.TotalBytesToReceive(&mut total)?; }
        current.0.received = u64::try_from(received).unwrap_or(0);
        current.0.total = u64::try_from(total).ok();
        if current.1.elapsed() >= PROGRESS_EVERY {
            current.1 = std::time::Instant::now();
            sender.send(current.0.clone());
        }
        Ok(())
    }));
    let (shared, sender) = (current.clone(), sink.clone());
    let state = StateChangedEventHandler::create(Box::new(move |operation, _| {
        let Some(operation) = operation else { return Ok(()) };
        let mut download = shared.borrow().0.clone();
        if download.state != model::DownloadState::InProgress { return Ok(()); }
        let (mut state, mut received) = (COREWEBVIEW2_DOWNLOAD_STATE::default(), 0i64);
        // SAFETY: idem.
        let read = unsafe { operation.State(&mut state).and_then(|()| operation.BytesReceived(&mut received)) };
        if read.is_ok() { download.received = u64::try_from(received).unwrap_or(download.received); }
        download.state = match read {
            // Sem o estado a linha ficaria em "baixando" para sempre: falha, e a operação para.
            Err(e) => {
                // SAFETY: idem.
                let _ = unsafe { operation.Cancel() };
                model::DownloadState::Failed { reason: format!("webview2_state: {}", e.message()) }
            }
            Ok(()) if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED => match super::downloads::settle(&dest, &download.file, &partial) {
                Ok((path, left)) => {
                    if let Some(e) = left {
                        crate::log_line(&format!("[nav] download copiado para {}, mas o arquivo de preparo ficou: {e}", path.display()));
                    }
                    model::DownloadState::Completed { path }
                }
                Err(e) => model::DownloadState::Failed { reason: e.to_string() },
            },
            Ok(()) if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED => {
                let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                // SAFETY: idem.
                let read = unsafe { operation.InterruptReason(&mut reason) };
                let _ = std::fs::remove_file(&partial);
                match read {
                    Ok(()) if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED => model::DownloadState::Canceled,
                    Ok(()) => model::DownloadState::Failed { reason: format!("webview2_interrupt_{}", reason.0) },
                    Err(e) => model::DownloadState::Failed { reason: format!("webview2_interrupt: {}", e.message()) },
                }
            }
            Ok(()) => return Ok(()),
        };
        if let model::DownloadState::Failed { reason } = &download.state { crate::log_line(&format!("[nav] download {} falhou: {reason}", download.guid)); }
        shared.borrow_mut().0 = download.clone();
        if let Some(downloads) = downloads.upgrade() { downloads.borrow_mut().remove(&download.guid); }
        sender.send(download);
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: thread da interface; os handlers vivem enquanto a operação os segurar.
    unsafe {
        if let Err(e) = operation.add_BytesReceivedChanged(&bytes, &mut token) {
            crate::log_line(&format!("[nav] andamento do download {guid} sem ouvinte: {}", e.message()));
        }
        // Sem o fim, o arquivo nunca sairia do preparo e a linha ficaria em "baixando": para já e mostra a falha.
        if let Err(e) = operation.add_StateChanged(&state, &mut token) {
            crate::log_line(&format!("[nav] fim do download {guid} sem ouvinte: {}", e.message()));
            // O fim fica gravado antes do Cancel e do envio: bytes que ainda cheguem não voltam a linha para "baixando".
            let mut failed = unfollowed;
            failed.state = model::DownloadState::Failed { reason: format!("webview2_state_handler: {}", e.message()) };
            current.borrow_mut().0 = failed.clone();
            if let Err(c) = operation.Cancel() { crate::log_line(&format!("[nav] download {guid} nao cancelado: {}", c.message())); }
            // Fora do mapa, nada mais apagaria o parcial: ele sai aqui.
            let _ = std::fs::remove_file(&leftover);
            sink.send(failed);
            return false;
        }
    }
    true
}

impl Engine {
    /// Falha da chamada nativa vira `error` do estado, para a tela mostrar.
    fn report(&self, result: wry::Result<()>) {
        if let Err(e) = result {
            let mut page = self.state.borrow_mut();
            page.error = Some(e.to_string());
            send(&self.events, &page);
        }
    }

    pub fn load(&self, url: &str) { self.report(self.view.load_url(url)); }
    pub fn back(&self) { self.report(self.view.evaluate_script("history.back()")); }
    pub fn forward(&self) { self.report(self.view.evaluate_script("history.forward()")); }
    pub fn reload(&self) { self.report(self.view.reload()); }
    /// `window.stop()` roda no documento atual e não cancela a navegação que ainda não trouxe o novo; no Windows o CDP
    /// cancela as duas.
    pub fn stop(&self) {
        #[cfg(target_os = "windows")]
        drop(self.cdp().call("Page.stopLoading", serde_json::json!({})));
        #[cfg(not(target_os = "windows"))]
        self.report(self.view.evaluate_script("window.stop()"));
    }

    #[cfg(target_os = "windows")]
    pub fn cdp(&self) -> std::rc::Rc<super::cdp::Cdp> {
        use wry::WebViewExtWindows;
        std::rc::Rc::new(super::cdp::Cdp::new(self.view.webview()))
    }

    pub fn alive(&self) -> bool { !self.dead.get() }

    /// Resultado da próxima janela nova pedida por esta página, um para cada `Event::NewTab` que ela mandou.
    #[cfg(target_os = "windows")]
    pub fn take_tab_request(&self) -> Option<TabRequest> { self.requests.borrow_mut().pop_front() }

    /// Cancela um download de qualquer aba do painel (a lista é do `Starter`), mesmo da que já fechou; o fim
    /// (`Canceled`) chega pelo canal de downloads como os outros.
    #[cfg(target_os = "windows")]
    pub fn cancel_download(&self, guid: &str) -> Result<(), String> {
        // Copiado antes: o `Cancel` pode avisar o fim na hora, e o aviso mexe nesta lista.
        let operation = self.downloads.borrow().get(guid).cloned().ok_or("download nao encontrado")?;
        // SAFETY: thread da interface, dona do WebView2.
        unsafe { operation.Cancel() }.map_err(|e| e.message().to_string())
    }

    /// Responde pelo CDP o diálogo nativo aberto; o `javascriptDialogClosed` tira o estado.
    #[cfg(target_os = "windows")]
    pub fn answer_dialog(&self, accept: bool, text: Option<&str>) -> impl std::future::Future<Output = Result<(), String>> + 'static + use<> {
        let mut params = serde_json::json!({"accept": accept});
        if let Some(text) = text { params["promptText"] = text.into(); }
        let (call, state, events) = (self.cdp().call("Page.handleJavaScriptDialog", params), self.state.clone(), self.events.clone());
        async move {
            let result = call.await.map(|_| ());
            // Sem diálogo na página o `javascriptDialogClosed` se perdeu: o estado ainda o mostraria e travaria os verbos.
            if result.as_ref().is_err_and(|e| e.contains("No dialog is showing")) {
                let mut page = state.borrow_mut();
                page.dialog = None;
                send(&events, &page);
            }
            result
        }
    }
    #[cfg(not(target_os = "windows"))]
    pub fn answer_dialog(&self, _accept: bool, _text: Option<&str>) -> impl std::future::Future<Output = Result<(), String>> + 'static + use<> {
        std::future::ready(Err("este sistema nao tem dialogo segurado".to_string()))
    }

    /// Página que caiu volta com `Reload` no mesmo WebView2: o processo da página renasce e o histórico fica.
    pub fn revive(&self) {
        self.dead.set(false);
        { let mut page = self.state.borrow_mut(); page.error = None; send(&self.events, &page); }
        self.reload();
        // A página nova pode vir sem os domínios ligados na que caiu; sem eles a próxima queda passaria calada.
        #[cfg(target_os = "windows")]
        if let Some(cdp) = &self._watch {
            drop(cdp.call("Page.enable", serde_json::json!({})));
            drop(cdp.call("Inspector.enable", serde_json::json!({})));
        }
    }

    /// Voltar/avançar de verdade, lidos do histórico do WebView2 depois de cada carga. Devolve a tarefa: o painel a
    /// roda, porque o motor não tem executor.
    #[cfg(target_os = "windows")]
    pub fn history(&self) -> impl std::future::Future<Output = ()> + 'static {
        let (call, state, events) = (self.cdp().call("Page.getNavigationHistory", serde_json::json!({})), self.state.clone(), self.events.clone());
        async move {
            let h = match call.await { Ok(h) => h, Err(e) => return eprintln!("[nav] historico nao lido: {e}") };
            let (index, count) = (h["currentIndex"].as_i64().unwrap_or(0), h["entries"].as_array().map_or(0, Vec::len) as i64);
            let mut page = state.borrow_mut();
            (page.can_back, page.can_forward) = (index > 0, index + 1 < count);
            send(&events, &page);
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
    pub fn place(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        #[cfg(target_os = "windows")]
        if let Some(page) = &self.page { return page.place(&self.view, bounds, window); }
        let hidden = self.placed.get().is_none();
        if self.placed.get() == Some(bounds) { return; }
        self.placed.set(Some(bounds));
        // Lógico: o wry converte para físico com o DPI da janela pai.
        self.report(self.view.set_bounds(Rect {
            position: LogicalPosition::new(f32::from(bounds.origin.x) as f64, f32::from(bounds.origin.y) as f64).into(),
            size: LogicalSize::new(f32::from(bounds.size.width) as f64, f32::from(bounds.size.height) as f64).into(),
        }));
        if hidden { self.report(self.view.set_visible(true)); self.asleep.set(false); }
    }

    /// A página da conversa num cartão mais alto que o quadro (`Page::place_card`).
    #[cfg(target_os = "windows")]
    pub fn place_card(&self, bounds: Bounds<Pixels>, slice: f32, window: &mut Window) {
        if let Some(page) = &self.page { page.place_card(&self.view, bounds, slice, window); }
    }

    /// A página informou outra altura (`Slice::resized`).
    #[cfg(target_os = "windows")]
    pub fn page_resized(&self) { if let Some(page) = &self.page { page.slice.resized(); } }

    /// Começo do trecho pintado, em px da página.
    #[cfg(target_os = "windows")]
    pub fn card_top(&self) -> f32 { self.page.as_ref().map_or(0., |page| page.slice.top()) }

    /// Estacionada e sem uso: escondida de verdade, o WebView2 para de compor quadros que ninguém vê.
    #[cfg(target_os = "windows")]
    pub fn sleep(&self) {
        if self.placed.get().is_none() && !self.asleep.replace(true) { self.report(self.view.set_visible(false)); }
    }

    /// Estaciona de novo, visível, antes de um verbo. Devolve se estava dormindo: aí o WebView2 precisa de um instante
    /// para voltar a compor antes de receber clique e tecla.
    #[cfg(target_os = "windows")]
    pub fn wake(&self) -> bool {
        if !self.asleep.replace(false) { return false; }
        self.park();
        true
    }

    /// Escondido de verdade (`SW_HIDE`), o WebView2 para de gerar quadros e o CDP perde clique, tecla e `shot`.
    /// Fica visível para o Chromium, mas fora da área do pai, que recorta a janela filha: ninguém a vê.
    #[cfg(target_os = "windows")]
    fn park(&self) {
        // Longe demais estoura os 16 bits do WM_MOVE em DPI alto; -3000 já tira os 1280 da área do pai.
        self.report(self.view.set_bounds(Rect {
            position: LogicalPosition::new(-3000.0, 0.0).into(),
            size: LogicalSize::new(1280.0, 800.0).into(),
        }));
        self.report(self.view.set_visible(true));
    }

    /// Página saiu da área visível ao rolar a conversa.
    pub fn pause(&self) { self.hide(); }

    pub fn hide(&self) {
        #[cfg(target_os = "windows")]
        if let Some(page) = &self.page { return page.hide(); }
        if self.placed.take().is_some() {
            #[cfg(target_os = "windows")]
            self.park();
            #[cfg(not(target_os = "windows"))]
            self.report(self.view.set_visible(false));
            // Página escondida com o foco do sistema deixaria o teclado sem dono.
            self.release_focus();
        }
    }

    // O painel é janela filha e recebe a entrada direto; só a página da conversa, pintada pelo app, passa por aqui.
    #[cfg(target_os = "windows")]
    pub fn pointer(&self, kind: Pointer, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) { self.mouse(kind, MouseButton::Left, at, clicks, modifiers) }
    #[cfg(target_os = "windows")]
    pub fn wheel(&self, at: Point<Pixels>, delta: Point<Pixels>) { self.scroll(at, delta, &Modifiers::default()) }
    #[cfg(target_os = "windows")]
    pub fn mouse(&self, kind: Pointer, button: MouseButton, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        if let Some(page) = &self.page { page.mouse(kind, button, at, clicks, modifiers); }
    }
    #[cfg(target_os = "windows")]
    pub fn scroll(&self, at: Point<Pixels>, delta: Point<Pixels>, modifiers: &Modifiers) {
        if let Some(page) = &self.page { page.scroll(at, delta, modifiers); }
    }
    #[cfg(target_os = "windows")]
    pub fn key(&self, down: bool, keystroke: &Keystroke) {
        if let Some(page) = &self.page && let Some(event) = super::keys::key_event(down, keystroke) { page.cdp.fire("Input.dispatchKeyEvent", event); }
    }
    #[cfg(target_os = "windows")]
    pub fn insert_text(&self, text: &str) {
        if let Some(page) = &self.page { page.cdp.fire("Input.insertText", serde_json::json!({"text": text})); }
    }
    /// Roda um script na página sem esperar o resultado. Pelo CDP, como no Linux: a fonte do app vai em base64 e passa
    /// de centenas de KB.
    #[cfg(target_os = "windows")]
    pub fn evaluate(&self, expression: &str) {
        match &self.page {
            Some(page) => page.cdp.fire("Runtime.evaluate", serde_json::json!({"expression": expression})),
            None => self.report(self.view.evaluate_script(expression)),
        }
    }
    /// Pede algo à página do assistente; no Windows vale como gesto da pessoa, que apertou o atalho.
    pub fn assistant_action(&self, action: &str) {
        let call = super::assistant_call(action);
        #[cfg(target_os = "windows")]
        if let Some(page) = &self.page { return page.cdp.fire("Runtime.evaluate", serde_json::json!({"expression": call, "userGesture": true})); }
        self.report(self.view.evaluate_script(&call));
    }
    /// Entrega a chave à página do assistente (`assistant_access`).
    pub fn assistant_access(&self, origin: &str, key: Option<(&str, &str)>) {
        let call = super::assistant_access(origin, key);
        #[cfg(target_os = "windows")]
        self.evaluate(&call);
        #[cfg(target_os = "macos")]
        self.report(self.view.evaluate_script(&call));
    }
    /// Conta à página do assistente em que pé está a conversa por voz (`assistant_voice`).
    pub fn assistant_voice(&self, origin: &str, detail: &serde_json::Value) {
        let call = super::assistant_voice(origin, detail);
        #[cfg(target_os = "windows")]
        self.evaluate(&call);
        #[cfg(target_os = "macos")]
        self.report(self.view.evaluate_script(&call));
    }
    /// Atualiza a cor de fundo padrão da página da conversa (opaca atrás do cartão, ou transparente).
    #[cfg(target_os = "windows")]
    pub fn set_page_style(&self, style: crate::browser::PageStyle) {
        if let Some(page) = &self.page {
            page.cdp.fire("Emulation.setDefaultBackgroundColorOverride", style.backdrop());
            if let Some(media) = style.media() { page.cdp.fire("Emulation.setEmulatedMedia", media); }
        }
    }
    #[cfg(target_os = "windows")]
    pub fn hide_scrollbars(&self, hidden: bool) {
        if let Some(page) = &self.page { page.cdp.fire("Emulation.setScrollbarsHidden", serde_json::json!({"hidden": hidden})); }
    }
    #[cfg(target_os = "windows")]
    pub fn set_zoom(&self, zoom: f32) { if let Some(page) = &self.page { page.set_zoom(zoom); } }
    /// A tela desenhou o último quadro: o próximo já pode ser decodificado.
    #[cfg(target_os = "windows")]
    pub fn frame_seen(&self) { if let Some(page) = &self.page { page.frames.seen(); } }
    /// Chamado ao chegar um quadro, na thread da interface: escreve-o na textura e diz se ela foi recriada (um desenho
    /// guardado ainda mostraria a antiga).
    #[cfg(target_os = "windows")]
    pub fn texture_replaced(&self) -> bool { self.page.as_ref().is_some_and(|page| page.frames.commit()) }
    #[cfg(not(target_os = "windows"))]
    pub fn mouse(&self, _kind: Pointer, _button: MouseButton, _at: Point<Pixels>, _clicks: usize, _modifiers: &Modifiers) {}
    #[cfg(not(target_os = "windows"))]
    pub fn scroll(&self, _at: Point<Pixels>, _delta: Point<Pixels>, _modifiers: &Modifiers) {}
    #[cfg(not(target_os = "windows"))]
    pub fn key(&self, _down: bool, _keystroke: &Keystroke) {}
    #[cfg(not(target_os = "windows"))]
    pub fn insert_text(&self, _text: &str) {}
    /// O WebView nasce sem foco no Windows: sem mover o foco aqui, o que se digita depois do Enter na barra não chega.
    #[cfg(target_os = "windows")]
    pub fn focus(&self, focused: bool) { if focused && self.page.is_none() { self.report(self.view.focus()); } }
    #[cfg(not(target_os = "windows"))]
    pub fn focus(&self, _focused: bool) {}
    /// A janela filha guarda o foco do sistema depois de um clique nela; sem devolver, o que se digita na barra vai à página.
    pub fn release_focus(&self) {
        #[cfg(target_os = "windows")]
        if self.page.is_some() { return; }
        self.report(self.view.focus_parent());
    }
}

/// Fechar a aba é soltar o motor: a WebView2 dela fecha sozinha, e as outras seguem no mesmo ambiente.
#[cfg(target_os = "windows")]
impl Drop for Engine {
    fn drop(&mut self) {
        match &self.page {
            Some(page) => page.frames.close(),
            // A janela filha que some com o foco do sistema deixaria o teclado sem dono, como ao esconder.
            None if self.placed.get().is_some() => { let _ = self.view.focus_parent(); }
            None => {}
        }
    }
}

#[cfg(target_os = "windows")]
mod page;
