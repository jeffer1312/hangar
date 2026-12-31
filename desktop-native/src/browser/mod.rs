//! Navegador embutido do painel lateral. Motor por sistema, mesma superfície de chamada:
//! Windows/macOS usam o webview do sistema (wry) como janela filha; Linux, um Chromium sem janela pintado pela GPUI.
//! Windows e Linux falam CDP, e neles o app atende o hangar-preview e a tela remota.
pub mod model;
pub mod downloads;
pub mod preview_fmt;
#[allow(dead_code)]
pub mod tabs;
#[cfg(not(target_os = "macos"))]
pub mod chrome_import;
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod control;
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod pick;
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod server;
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod relay;
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod external;
#[cfg(target_os = "windows")]
pub mod cdp;
#[cfg(not(target_os = "macos"))]
pub mod keys;
#[cfg(target_os = "windows")]
pub(crate) mod frames;
/// Mesmo nome nos dois sistemas: uma sessão CDP no pipe do Chromium faz o papel do CDP do WebView2.
#[cfg(target_os = "linux")]
pub mod cdp {
    pub use super::chromium::pipe::Session as Cdp;
}

#[cfg(target_os = "linux")]
mod chromium;
#[cfg(target_os = "linux")]
pub use chromium::{Engine, POPUP_GONE, Wake, Warm, carry::take_notice as take_cookie_notice, pipe::is_loopback_cookie};

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod wry_engine;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use wry_engine::Engine;
#[cfg(target_os = "windows")]
pub use wry_engine::TabRequest;

#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy)]
pub(crate) struct PageStyle {
    pub background: Option<(u8, u8, u8)>,
    pub dark: Option<bool>,
}

#[cfg(not(target_os = "macos"))]
impl PageStyle {
    pub fn media(self) -> Option<serde_json::Value> {
        let mode = if self.dark? { "dark" } else { "light" };
        Some(serde_json::json!({"features": [{"name": "prefers-color-scheme", "value": mode}]}))
    }

    // O tema automático pode mudar enquanto o motor abre a página.
    fn refresh_media(&mut self, dark: bool) -> Option<serde_json::Value> {
        if self.dark? == dark { return None; }
        self.dark = Some(dark);
        self.media()
    }

    pub fn backdrop(self) -> serde_json::Value {
        let (r, g, b, a) = self.background.map_or((0, 0, 0, 0), |(r, g, b)| (r, g, b, 1));
        serde_json::json!({"color": {"r": r, "g": g, "b": b, "a": a}})
    }
}

/// O endereço do assistente próprio já pronto para abrir.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantSite {
    pub url: String,
    /// A única origem que abre o microfone e fala com o app.
    pub origin: String,
    /// A faixa: sem fundo, a conversa por baixo aparece.
    pub transparent: bool,
    pub dark: bool,
    /// Vai na frente de cada mensagem do script do app: um quadro de fora tem a mesma ponte, mas não lê o script.
    pub token: String,
}

impl AssistantSite {
    #[cfg(not(target_os = "macos"))]
    pub fn style(&self) -> PageStyle { PageStyle { background: (!self.transparent).then_some((255, 255, 255)), dark: Some(self.dark) } }

    /// `None` quando não é um endereço web (`http`/`https`, sem usuário e senha). Leva `hangar=1` para a página saber que
    /// está dentro do app.
    pub fn new(address: &str, transparent: bool, dark: bool) -> Option<Self> {
        let mut url = url::Url::parse(address.trim()).ok()?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() { return None; }
        if !url.query_pairs().any(|(key, _)| key == "hangar") { url.query_pairs_mut().append_pair("hangar", "1"); }
        Some(Self { origin: url.origin().ascii_serialization(), url: url.into(), transparent, dark, token: String::new() })
    }
}

/// O lado da página: `window.hangarAssistant.postMessage(texto)` e `features`, os pedidos que este app atende, só no quadro principal da origem configurada, e o ícone
/// dela, desenhado em PNG para o botão da barra. Conta também o documento que começa (`document`) e o que o servidor não
/// conseguiu entregar (`down`). `send` é a chamada que entrega o texto `m` ao app neste sistema.
pub fn assistant_script(site: &AssistantSite, send: &str) -> String {
    let (origin, token) = (serde_json::Value::from(site.origin.as_str()), serde_json::Value::from(site.token.as_str()));
    format!(r#"(()=>{{
if(window!==top||location.origin!=={origin}||window.hangarAssistant)return;
const send=t=>{{const m={token}+t;{send}}};
send('{{"type":"document"}}');
addEventListener('DOMContentLoaded',()=>{{if(performance.getEntriesByType('navigation')[0]?.responseStatus>=500)send('{{"type":"down"}}')}});
Object.defineProperty(window,'hangarAssistant',{{value:Object.freeze({{postMessage:m=>send(String(m)),features:Object.freeze(['session','access','voice'])}})}});
addEventListener('load',()=>{{
const links=[...document.querySelectorAll('link[rel~="icon"][href]')];
const pick=links.find(l=>/svg/.test(l.type+l.href))||links[links.length-1];
const img=new Image();
img.onload=()=>{{try{{const c=document.createElement('canvas');c.width=c.height=64;c.getContext('2d').drawImage(img,0,0,64,64);send(JSON.stringify({{type:'icon',data:c.toDataURL('image/png')}}))}}catch{{}}}};
img.src=pick?pick.href:'/favicon.ico';
}});
}})()"#)
}

/// Roda antes dos scripts de todo documento, em todo quadro: fora da origem configurada, o microfone, a câmera e a tela somem.
/// Vale para o que não tem resposta de rede onde pôr a política (`blob:`) e para o quadro que o motor não identifica. A
/// janela nova já vira navegação na própria aba; aqui ela não é devolvida, porque nasceria sem este script.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn foreign_guard(origin: &str) -> String {
    let origin = serde_json::Value::from(origin);
    format!(r#"(()=>{{
if(self.origin==={origin})return;
const no=()=>Promise.reject(new DOMException('','NotAllowedError'));
const cut=(t,k,value)=>{{if(t&&k in t)Object.defineProperty(t,k,{{value,writable:false,configurable:false}})}};
if(typeof MediaDevices!=='undefined')for(const k of ['getUserMedia','getDisplayMedia'])cut(MediaDevices.prototype,k,no);
for(const k of ['getUserMedia','webkitGetUserMedia'])cut(Navigator.prototype,k,(_,ok,bad)=>{{if(bad)bad(new DOMException('','NotAllowedError'))}});
cut(window,'open',u=>{{if(u)location.href=u;return null}});
}})()"#)
}

/// O Chromium sem janela não tem onde pedir a chave de acesso: o Chrome completo e o Ardia esperam para sempre e, no meio
/// tempo, ignoram o clique na página. Sem a API, ela oferece outra forma de entrar; quem não confere recebe a recusa na hora.
#[cfg(target_os = "linux")]
pub const NO_PASSKEY: &str = r#"(()=>{
delete self.PublicKeyCredential;
const c=self.CredentialsContainer&&CredentialsContainer.prototype;
if(c)for(const k of ['get','create']){const own=c[k];Object.defineProperty(c,k,{configurable:true,writable:true,value:function(o){
return o&&o.publicKey?Promise.reject(new DOMException('','NotAllowedError')):own.apply(this,arguments)}})}
})()"#;

/// O pedido do app à página: `talk` ou `stop`.
pub fn assistant_call(action: &str) -> String {
    format!("window.dispatchEvent(new CustomEvent('hangar-assistant',{{detail:{{action:{}}}}}))", serde_json::Value::from(action))
}

/// A resposta ao pedido `access`: onde o Hangar atende e a chave da página, ou nulos sem ela. A origem é conferida no próprio
/// documento: entre o pedido e a entrega a página pode ter ido para outro site. E antes de `isSecureContext`, que outro site
/// pode trocar por um getter que lê este script.
pub fn assistant_access(origin: &str, key: Option<(&str, &str)>) -> String {
    let detail = serde_json::json!({"action": "access", "url": key.map(|(url, _)| url), "token": key.map(|(_, token)| token)});
    format!("(()=>{{if(window===top&&location.origin==={}&&isSecureContext)window.dispatchEvent(new CustomEvent('hangar-assistant',{{detail:{detail}}}))}})()",
        serde_json::Value::from(origin))
}

/// Em que pé está a conversa por voz do app, para a página desenhar a orbe dela. A origem é conferida no próprio documento, como
/// na chave: o que se fala não vai a outro site.
pub fn assistant_voice(origin: &str, detail: &serde_json::Value) -> String {
    format!("(()=>{{if(window===top&&location.origin==={})window.dispatchEvent(new CustomEvent('hangar-assistant',{{detail:{detail}}}))}})()",
        serde_json::Value::from(origin))
}

/// JS que preenche o primeiro campo de senha VISÍVEL e o texto/email antes dele. Valor como literal JSON (nunca
/// concatenado na string do script): senha com aspas, barra ou template não vira código. Devolve `true` se achou.
/// Antes de tudo confere a origem: entre a leitura e a injeção a aba pode ter ido para outro site.
#[cfg(not(target_os = "macos"))]
pub fn inject_login_js(origin: &str, user: &str, pass: &str) -> String {
    let arg = serde_json::json!({"origem": origin, "usuario": user, "senha": pass}).to_string();
    let mut js = String::from("(() => { const {origem, usuario, senha} = ");
    js.push_str(&arg);
    js.push_str(
        r#";
if (!isSecureContext || location.origin !== origem) return false;
const vis = (el) => el && el.offsetParent !== null && !el.disabled && !el.readOnly;
const inputs = [];
const walk = (root) => { for (const el of root.querySelectorAll('*')) { if (el.tagName === 'INPUT') inputs.push(el); if (el.shadowRoot) walk(el.shadowRoot); } };
walk(document);
const pw = inputs.find((el) => el.type === 'password' && vis(el));
if (!pw) return false;
const set = (el, v) => { const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, v); el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true })); };
set(pw, senha);
if (usuario) { const before = inputs.slice(0, inputs.indexOf(pw)); const user = before.reverse().find((el) => vis(el) && /^(text|email|tel|)$/i.test(el.type)); if (user) set(user, usuario); }
return true;
})()"#,
    );
    js
}

pub enum Event {
    State(model::PageState),
    /// Quadro novo para desenhar; só o motor que pinta pela GPUI manda.
    // Fica em todo sistema para o `if let` de quem recebe não virar padrão irrefutável.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Frame,
    /// Mensagem da página da conversa (`window.hangarHost`), JSON cru no formato do MCP Apps, ou da do assistente próprio.
    Host(String),
    /// Clique ou tecla da pessoa dentro da página nativa (Windows): a GPUI não os vê.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    UserInput,
    /// Esc dentro da página nativa (Windows): cancela a escolha de elemento, que a GPUI não veria.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    Escape,
    /// Popup de verdade aberto pela página (janela com `window.opener`, o login OAuth): o painel o adota pelo alvo.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Popup(String),
    /// A página deste motor fechou sozinha (popup que chamou `window.close()`).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Closed,
    /// Página nova pedida pela página (link `_blank`, `window.open` sem janela de popup): o painel a abre como aba.
    #[allow(dead_code)]
    NewTab(NewTab),
    /// Atalho de aba (Ctrl+T, Ctrl+W, Ctrl+Tab) dentro da página nativa (Windows): a GPUI não o vê.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    TabKey(TabKey),
    /// Endereço de app da máquina (`slack://…`, `mailto:…`) que a página pediu: a página fica onde está e o sistema
    /// o abre (`model::external_url`).
    External(String),
    /// Texto que a página copiou (botão "Copiar"): o Chromium sem janela só o põe na área de transferência dele.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Copied(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum TabKey { New, Close, Next, Previous }

/// A página nova que o motor entrega: no Linux, o alvo já marcado como do app.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub struct NewTab { pub target: String }

/// A página nova que o motor entrega: no Windows, o endereço pedido.
#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub struct NewTab { pub url: String }

/// Para onde vai o andamento dos downloads de uma aba: o canal do painel, com o número dela. Um canal por painel, não
/// por motor: o download segue depois que a aba fecha ou troca de motor, e o fim ainda precisa chegar à lista. O número
/// mora numa célula porque a aba que a página abriu só o recebe ao entrar na faixa.
#[derive(Clone)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct DownloadSink {
    tab: std::rc::Rc<std::cell::Cell<tabs::TabId>>,
    panel: async_channel::Sender<(tabs::TabId, model::Download)>,
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
impl DownloadSink {
    pub fn new(tab: std::rc::Rc<std::cell::Cell<tabs::TabId>>, panel: async_channel::Sender<(tabs::TabId, model::Download)>) -> Self {
        Self { tab, panel }
    }

    /// O mesmo canal do painel, para a aba cujo número está em `tab`.
    pub fn for_tab(&self, tab: std::rc::Rc<std::cell::Cell<tabs::TabId>>) -> Self { Self { tab, panel: self.panel.clone() } }

    pub fn send(&self, download: model::Download) { let _ = self.panel.try_send((self.tab.get(), download)); }
}

/// Vagas da faixa vistas de fora do painel: as abas abertas (o painel informa a cada mudança) e as reservadas para
/// páginas que ainda nascem. A reserva sai antes do motor nascer: duas janelas pedidas em seguida não passam as duas
/// pela mesma vaga, e a aba da pessoa não toma a vaga de uma que já está a caminho.
#[derive(Clone, Default)]
pub struct TabRoom {
    open: std::rc::Rc<std::cell::Cell<usize>>,
    reserved: std::rc::Rc<std::cell::Cell<usize>>,
}

impl TabRoom {
    pub fn set_open(&self, open: usize) { self.open.set(open); }

    pub fn full(&self) -> bool { self.open.get() + self.reserved.get() >= tabs::MAX_TABS }

    /// Uma vaga para a aba que vai nascer, até a reserva cair (a aba entrou na faixa, ou não nasceu).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn reserve(&self) -> Option<Reservation> {
        if self.full() { return None; }
        self.reserved.set(self.reserved.get() + 1);
        Some(Reservation(self.reserved.clone()))
    }
}

#[must_use]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct Reservation(std::rc::Rc<std::cell::Cell<usize>>);

impl Drop for Reservation {
    fn drop(&mut self) { self.0.set(self.0.get().saturating_sub(1)); }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Down,
    Up,
    Move,
}

/// Zoom que dá para aplicar: zero, negativo, infinito ou NaN viram 1 (dividiriam o viewport por nada).
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn valid_zoom(zoom: f32) -> f32 { if zoom.is_finite() && zoom > 0. { zoom } else { 1. } }

/// Ponto da tela (px lógicos, relativo à página) em px CSS da página ampliada: com zoom, ela vê `1/zoom` do espaço.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn unzoom(p: gpui_kit::Point<gpui_kit::Pixels>, zoom: f32) -> gpui_kit::Point<gpui_kit::Pixels> {
    let z = valid_zoom(zoom);
    gpui_kit::point(gpui_kit::px(f32::from(p.x) / z), gpui_kit::px(f32::from(p.y) / z))
}

/// Pixels do quadro da página por px lógico, na escala da janela. No Windows a página sai no dobro da tela e a GPU a
/// reduz: em 1x o texto dela sai borrado ao lado do texto do app. Arredondado para cima, porque em fator inteiro a
/// WebView2 desenha as letras mais nítidas do que no dobro exato (2,5 numa tela a 125%), mesmo com a redução quebrada.
pub fn frame_scale(scale: f32) -> f32 { if cfg!(target_os = "windows") { (scale * 2.).ceil() } else { scale } }

/// Folga acima e abaixo do visível: rolar dentro dela não espera quadro novo.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const SLICE_MARGIN: f32 = 600.;

/// Onde o trecho deve começar para cobrir `visible` (px da página) com a folga; `None` quando o de `shown` já cobre.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn slice_top(height: f32, slice: f32, shown: f32, (from, to): (f32, f32)) -> Option<f32> {
    let margin = SLICE_MARGIN.min((slice - (to - from)).max(0.) * 0.35);
    let (first, last) = ((from - margin).max(0.), (to + margin).min(height));
    if shown <= first + 0.5 && shown + slice >= last - 0.5 { return None; }
    // Passos de 64 px: rolagem contínua não vira um pedido por quadro. Sem folga, o passo não descobre o visível.
    let want = (((from + to - slice) / 128.).round() * 64.).max(to - slice).min(from).clamp(0., (height - slice).max(0.)).floor();
    ((want - shown).abs() > 1.).then_some(want)
}

/// Quanto a página estava rolada no quadro do screencast. Vem no `metadata` dele: perguntar à parte daria a de outro.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn page_top(metadata: &serde_json::Value) -> f32 {
    metadata["scrollOffsetY"].as_f64().filter(|v| v.is_finite() && *v > 0.).map_or(0., |v| v as f32)
}

/// O último trecho pedido, para não repetir o que ainda não chegou, e onde começa o pintado.
#[derive(Default)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct Slice { asked: std::cell::Cell<Option<f32>>, seen: std::cell::Cell<f32>, top: std::cell::Cell<f32> }

#[cfg_attr(target_os = "macos", allow(dead_code))]
impl Slice {
    /// A cada pintura: o script que leva a página ao trecho novo, quando o de `shown` não basta.
    pub fn follow(&self, height: f32, slice: f32, shown: f32, visible: (f32, f32)) -> Option<String> {
        // Chegou um trecho (o pedido, ou o que a tecla rolou na página): o pedido anterior não vale mais.
        if self.seen.replace(shown) != shown { self.asked.set(None); }
        let want = slice_top(height, slice, shown, visible)?;
        // O trecho a caminho já cobre: rolagem rápida não vira um pedido por passo.
        if self.asked.get().is_some_and(|asked| slice_top(height, slice, asked, visible).is_none()) { return None; }
        (self.asked.replace(Some(want)) != Some(want)).then(|| format!(
            "document.documentElement.style.scrollbarWidth='none';scrollTo({{top:{want},left:0,behavior:'instant'}})"))
    }

    /// O documento mudou de altura: o pedido feito com ele mais curto parou antes do lugar e vale de novo.
    pub fn resized(&self) { self.asked.set(None); }

    /// Começo do trecho pintado, em px da página.
    pub fn top(&self) -> f32 { self.top.get() }

    /// Página que cabe no quadro: sem trecho.
    pub fn whole(&self) { self.top.set(0.); self.asked.set(None); }

    /// Onde pintar, no cartão, o quadro tirado com a página rolada em `top`.
    pub fn paint_at(&self, mut bounds: gpui_kit::Bounds<gpui_kit::Pixels>, top: f32) -> gpui_kit::Bounds<gpui_kit::Pixels> {
        self.top.set(top);
        bounds.origin.y += gpui_kit::px(top);
        bounds
    }

    /// Ponto do cartão na janela da página, que é onde o motor recebe a entrada. Com um trecho pedido, a página já rolou
    /// até ele quando a entrada chega, mesmo com o quadro antigo ainda na tela.
    pub fn local(&self, at: gpui_kit::Point<gpui_kit::Pixels>) -> gpui_kit::Point<gpui_kit::Pixels> {
        gpui_kit::point(at.x, at.y - gpui_kit::px(self.asked.get().unwrap_or(self.top.get())))
    }
}

/// Parte do cartão que a janela mostra agora, em px a partir do topo dele.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn visible_part(bounds: gpui_kit::Bounds<gpui_kit::Pixels>, window: &gpui_kit::Window) -> (f32, f32) {
    let mask = window.content_mask().bounds;
    let (top, height) = (f32::from(bounds.top()), f32::from(bounds.size.height));
    let from = (f32::from(mask.top()) - top).clamp(0., height);
    (from, (f32::from(mask.bottom()) - top).clamp(from, height))
}

/// Retângulo em pixels inteiros da tela onde o quadro do screencast é pintado, em `size` px lógicos: posição ou
/// largura fracionada faz a GPU reamostrar a textura e o texto perde a nitidez. Sempre no tamanho do próprio quadro, a
/// partir do canto do cartão, que recorta o que sobra: o quadro de antes de um resize esticado até a moldura nova
/// deformava a página até o próximo chegar.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn frame_rect(bounds: gpui_kit::Bounds<gpui_kit::Pixels>, (w, h): (f32, f32), scale: f32) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    use gpui_kit::{Bounds, point, px, size};
    let snap = |v: f32| px((v * scale).round() / scale);
    Bounds { origin: point(snap(f32::from(bounds.origin.x)), snap(f32::from(bounds.origin.y))), size: size(snap(w), snap(h)) }
}

#[cfg(test)]
mod tests {
    use super::{DownloadSink, TabRoom, frame_rect, model, tabs::MAX_TABS, unzoom, valid_zoom};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn the_assistant_address_is_web_only_and_says_it_runs_inside_the_app() {
        let site = |address: &str| super::AssistantSite::new(address, false, true);
        let plain = site(" https://assistant.test/desk?tab=a#top ").unwrap();
        assert_eq!((plain.url.as_str(), plain.origin.as_str()), ("https://assistant.test/desk?tab=a&hangar=1#top", "https://assistant.test"));
        assert_eq!(site("http://localhost:8080").unwrap().origin, "http://localhost:8080");
        assert_eq!(site("https://assistant.test/?hangar=1").unwrap().url, "https://assistant.test/?hangar=1", "não repete");
        for bad in ["", "assistant.test", "file:///etc/passwd", "javascript:alert(1)", "https://me:pw@assistant.test/", "hangar://assistant/talk"] {
            assert_eq!(site(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_page_key_only_goes_to_the_main_frame_of_its_origin() {
        let script = super::assistant_access("https://assistant.test", Some(("http://127.0.0.1:8765/", "a'\"</script>")));
        let guard = script.find(r#"location.origin==="https://assistant.test""#).expect("confere a origem");
        let secure = script.find("isSecureContext").expect("confere o contexto");
        assert!(script.contains("window===top&&") && guard < secure && secure < script.find("dispatchEvent").unwrap(), "{script}");
        assert!(script.contains(r#""token":"a'\"</script>""#), "o valor entra como literal JSON: {script}");
        assert!(super::assistant_access("https://assistant.test", None).contains(r#""token":null"#));
    }

    #[test]
    fn what_is_said_in_the_call_only_goes_to_the_main_frame_of_the_origin() {
        let script = super::assistant_voice("https://assistant.test", &serde_json::json!({"type": "voice", "state": "listening", "text": "a\"b", "level": 0.5}));
        let guard = script.find(r#"window===top&&location.origin==="https://assistant.test""#).expect("confere a origem");
        assert!(guard < script.find("dispatchEvent").unwrap(), "{script}");
        assert!(script.contains(r#""text":"a\"b""#), "o texto entra como literal JSON: {script}");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_slice_follows_what_the_window_shows() {
        use super::{Slice, slice_top};
        assert_eq!(slice_top(1800., 1800., 0., (0., 900.)), None, "página que cabe no quadro nunca rola");
        assert_eq!(slice_top(18000., 4000., 0., (0., 900.)), None);
        assert_eq!(slice_top(18000., 4000., 0., (2300., 3200.)), None, "dentro da folga");
        let moved = slice_top(18000., 4000., 0., (3400., 4300.)).unwrap();
        assert!(moved <= 2400. && moved + 4000. >= 5300., "cobre o visível com a folga: {moved}");
        assert_eq!(slice_top(18000., 4000., moved, (3400., 4300.)), None, "o que chegou basta");
        assert_eq!(slice_top(18000., 4000., 0., (17500., 18000.)), Some(14000.), "para no fim da página");
        assert_eq!(slice_top(18000., 2600., 0., (3400., 6000.)), Some(3400.), "trecho do tamanho da janela a cobre inteira");
        assert_eq!(slice_top(900., 900., 3000., (0., 900.)), Some(0.), "a página encolheu: volta ao começo");

        let slice = Slice::default();
        let at_end = (17500., 18000.);
        assert!(slice.follow(18000., 4000., 0., at_end).is_some_and(|script| script.contains("14000")));
        assert_eq!(slice.follow(18000., 4000., 0., at_end), None, "o pedido em voo não se repete");
        assert_eq!(slice.follow(18000., 4000., 0., (15000., 15900.)), None, "o trecho a caminho já cobre");
        let click = gpui_kit::point(gpui_kit::px(10.), gpui_kit::px(17600.));
        assert_eq!(f32::from(slice.local(click).y), 3600., "o clique antes do quadro novo já vai ao trecho pedido");
        assert_eq!(slice.follow(18000., 4000., 14000., at_end), None);
        let early = Slice::default();
        assert!(early.follow(18000., 4000., 0., at_end).is_some());
        early.resized();
        assert!(early.follow(18000., 4000., 0., at_end).is_some(), "a página cresceu depois do pedido: pede de novo");
        assert!(slice.follow(18000., 4000., 0., at_end).is_some(), "a tecla rolou a página de volta: pede de novo");
    }

    #[test]
    fn conversation_page_media_tracks_the_app_except_for_own_theme() {
        for (dark, expected) in [(true, "dark"), (false, "light")] {
            let style = super::PageStyle { background: None, dark: Some(dark) };
            let media = style.media().expect("missing app color scheme");
            assert_eq!(media["features"][0]["name"], "prefers-color-scheme");
            assert_eq!(media["features"][0]["value"], expected);
        }
        assert!(super::PageStyle { background: Some((255, 255, 255)), dark: None }.media().is_none());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn initial_media_rechecks_the_scheme_before_document_scripts() {
        let mut style = super::PageStyle { background: None, dark: Some(false) };
        assert_eq!(style.refresh_media(true).unwrap()["features"][0]["value"], "dark");
        assert!(style.refresh_media(true).is_none());
        style.dark = None;
        assert!(style.refresh_media(true).is_none());
    }

    fn download(guid: &str, state: model::DownloadState) -> model::Download {
        model::Download { guid: guid.into(), file: "a.zip".into(), url: "https://site.test/a.zip".into(), received: 0, total: None, state }
    }

    #[test]
    fn every_tab_of_a_panel_reports_on_the_one_panel_channel() {
        let (panel, received) = async_channel::unbounded();
        let first = DownloadSink::new(Rc::new(Cell::new(1)), panel);
        // A aba que a página abriu ainda não tem número quando o motor dela nasce.
        let slot = Rc::new(Cell::new(0));
        let second = first.for_tab(slot.clone());
        first.send(download("g1", model::DownloadState::InProgress));
        second.send(download("g2", model::DownloadState::InProgress));
        slot.set(4);
        second.send(download("g2", model::DownloadState::Canceled));
        let got: Vec<(u32, String, model::DownloadState)> = std::iter::from_fn(|| received.try_recv().ok()).map(|(tab, d)| (tab, d.guid, d.state)).collect();
        assert_eq!(got, [
            (1, "g1".into(), model::DownloadState::InProgress),
            (0, "g2".into(), model::DownloadState::InProgress),
            (4, "g2".into(), model::DownloadState::Canceled),
        ]);
    }

    #[test]
    fn a_sink_outlives_the_engine_that_used_it() {
        let (panel, received) = async_channel::unbounded();
        let sink = DownloadSink::new(Rc::new(Cell::new(2)), panel);
        // O motor da aba guardava uma cópia; ele sai, e o download ainda termina na lista.
        let engine_copy = sink.clone();
        drop(engine_copy);
        sink.send(download("g", model::DownloadState::Completed { path: "/d/a.zip".into() }));
        assert_eq!(received.try_recv().ok().map(|(tab, d)| (tab, d.state)), Some((2, model::DownloadState::Completed { path: "/d/a.zip".into() })));
    }

    #[test]
    fn a_reserved_slot_counts_until_the_tab_takes_it() {
        let room = TabRoom::default();
        room.set_open(MAX_TABS - 2);
        let first = room.reserve().expect("cabe a sétima");
        let second = room.reserve().expect("cabe a oitava");
        assert!(room.full() && room.reserve().is_none(), "duas janelas a caminho ocupam as duas vagas");
        // A primeira entrou na faixa: o painel conta a aba, e a reserva cai.
        room.set_open(MAX_TABS - 1);
        drop(first);
        assert!(room.full(), "a segunda ainda está a caminho");
        // A segunda não nasceu: a vaga volta.
        drop(second);
        assert!(!room.full());
        assert!(room.reserve().is_some());
    }
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn frame_of_another_size_keeps_its_own_size() {
        let card = Bounds { origin: point(px(10.), px(20.)), size: size(px(720.), px(487.)) };
        // Quadro de antes do resize: fica no tamanho dele, recortado pelo cartão.
        let old = frame_rect(card, (1238., 422.), 1.);
        assert_eq!(old.origin, point(px(10.), px(20.)));
        assert_eq!(old.size, size(px(1238.), px(422.)), "quadro antigo não estica até o cartão");
    }

    #[test]
    fn frame_rect_snaps_to_device_pixels() {
        let card = Bounds { origin: point(px(10.3), px(20.6)), size: size(px(100.), px(50.)) };
        let r = frame_rect(card, (100.3, 50.), 1.5);
        assert_eq!(r.origin, point(px(10.), px(31. / 1.5)));
        assert_eq!(r.size, size(px(100.), px(50.)));
    }

    #[test]
    fn unzoom_divides_screen_points() {
        assert_eq!(unzoom(point(px(200.), px(100.)), 2.), point(px(100.), px(50.)));
        assert_eq!(unzoom(point(px(200.), px(100.)), 0.5), point(px(400.), px(200.)));
        assert_eq!(unzoom(point(px(7.), px(9.)), 0.), point(px(7.), px(9.)), "zoom inválido não divide por zero");
    }

    #[test]
    fn invalid_zoom_is_one() {
        for bad in [0., -1., f32::NAN, f32::INFINITY] { assert_eq!(valid_zoom(bad), 1.); }
        assert_eq!(valid_zoom(1.5), 1.5);
    }
}
