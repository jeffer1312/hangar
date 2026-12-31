//! Página publicada pelo agente desenhada dentro da conversa: viva no Linux e no Windows, imagem estática no macOS.
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    net::IpAddr,
    rc::{Rc, Weak},
};

use serde::Deserialize;

use super::*;
use crate::browser::{Engine, Pointer};

mod site;
use site::{loopback_site, swap_origin};

pub const LIVE_MAX: usize = 4;
const MIN: u32 = 80;
const MAX: u32 = 20_000;
/// A página viva mais alta que isto é desenhada por trechos.
const SLICE_MAX: f32 = 4000.;
/// A imagem do servidor é tirada até esta altura.
const STATIC_MAX: f32 = 4000.;
const VIEWPORT_MAX: f32 = 2000.;
/// O cartão passa da coluna isto de cada lado, para o texto da página alinhar com o da resposta.
const BLEED: f32 = 9.;
/// Lado máximo do quadro da página, em pixels: cabe na textura da placa e segura a memória em tela de escala alta.
const FRAME_MAX: f32 = 6000.;
/// Teto de textura das placas de mesa (Direct3D 11 e Vulkan): até ele, o quadro cresce para cobrir uma janela mais alta que o trecho.
const TEXTURE_MAX: f32 = 16384.;
const FALLBACK: f32 = 240.;
/// Fração da coluna visível que limita o site: ele tem moldura fixa e rola por dentro.
const VIEWPORT_RATIO: f32 = 0.75;
const VIEWPORT_MIN: f32 = 360.;
/// Moldura do site (modo URL) sem altura pedida; o servidor já manda esta, o app repete para resultado antigo.
const SITE_HEIGHT: u32 = 640;
/// Clique ou tecla na página que ainda vale como gesto para ela abrir um link.
pub(super) const GESTURE: Duration = Duration::from_secs(2);
/// Espera do último quadro da página que sai do orçamento.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const PARK_SHOT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PageRef {
    pub id: String, pub title: String, #[serde(default)] pub height: Option<u32>, #[serde(default)] pub heights: BTreeMap<u32, u32>,
    // A página leva as próprias cores: o app não lhe passa o tema.
    #[serde(default)] pub own_theme: bool,
    // Site de verdade (modo URL): o cartão abre o endereço em vez de um documento.
    #[serde(default)] pub url: Option<String>,
    // Apresentação: na conversa só o cartão com o botão que a abre.
    #[serde(default)] pub presentation: Option<super::presentation::Deck>,
}

/// O resultado de MCP chega como texto, como lista de blocos `{type: "text", text}` ou, no Codex, como o
/// CallToolResult inteiro (`content` + `structuredContent`): o estruturado vence, senão os blocos são juntados.
pub fn page_from_result(tool_name: &str, result: &str) -> Option<PageRef> {
    if !conversation::is_page_call(Some(tool_name)) { return None; }
    #[derive(Deserialize)]
    struct Out { hangar_page: PageRef }
    let mut page = serde_json::from_value::<Out>(result_value(result)?).ok()?.hangar_page;
    page.url = site(page.url);
    Some(page)
}

/// Evento `page` do SSE: a página publicada antes de o resultado da chamada chegar ao transcript, com a hora da publicação.
pub fn page_from_event(data: Value) -> Option<(PageRef, f64)> {
    #[derive(Deserialize)]
    struct Wire { hangar_page: PageRef, ts: f64 }
    let Wire { mut hangar_page, ts } = serde_json::from_value(data).ok()?;
    hangar_page.url = site(hangar_page.url);
    Some((hangar_page, ts))
}

fn site(url: Option<String>) -> Option<String> {
    url.filter(|u| u.starts_with("http://") || u.starts_with("https://"))
}

pub(super) fn result_value(result: &str) -> Option<Value> {
    // O rascunho com print chega com um bloco `[Image: source: …]` antes do JSON: sem ler bloco a bloco, ele vira falha.
    let join = |blocks: &[Value]| {
        let texts: Vec<&str> = blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
        serde_json::from_str::<Value>(&texts.concat()).ok()
            .or_else(|| texts.iter().find_map(|t| serde_json::from_str::<Value>(t).ok().filter(Value::is_object)))
    };
    let unwrap = |value: Value| -> Option<Value> {
        Some(match value {
            Value::Array(blocks) => join(&blocks)?,
            Value::Object(ref o) if o.get("hangar_page").is_none() && o.get("content").is_some_and(Value::is_array) => {
                // O structuredContent só vence trazendo o que os cartões leem; vazio ou de outro formato, valem os blocos de texto.
                match o.get("structuredContent") {
                    Some(s) if ["hangar_page", "note", "notes", "deleted"].iter().any(|k| s.get(k).is_some()) => s.clone(),
                    _ => join(o["content"].as_array()?)?,
                }
            }
            other => other,
        })
    };
    let stream_value = |s: &str| {
        serde_json::Deserializer::from_str(s).into_iter::<Value>().next()
            .and_then(Result::ok)
            .filter(|v| v.is_object() || v.is_array())
            .and_then(unwrap)
    };
    let plausible_json_start = |s: &str| -> bool {
        let mut chars = s.chars();
        let Some(first) = chars.next() else { return false; };
        let next = chars.find(|c| !c.is_whitespace());
        match (first, next) {
            ('{', Some('"' | '}')) => true,
            ('[', Some('{' | '[' | '"' | '-' | '0'..='9' | 't' | 'f' | 'n' | ']')) => true,
            _ => false,
        }
    };
    serde_json::from_str::<Value>(result).ok().and_then(unwrap)
        // Resultados com texto antes ou depois do JSON (como `[Resource offloaded …]` ou prefixo de status).
        .or_else(|| stream_value(result.trim_start()))
        .or_else(|| {
            result.char_indices()
                .filter(|&(idx, ch)| (ch == '{' || ch == '[') && plausible_json_start(&result[idx..]))
                .find_map(|(idx, _)| stream_value(&result[idx..]))
        })
}

/// Chamada de página que terminou sem `hangar_page` (erro da tool, formato desconhecido): o texto recebido,
/// cortado, para o cartão mostrar. Rascunho não é falha: segue como chamada comum.
pub fn page_failure(tool_name: &str, result: &str) -> Option<String> {
    if !conversation::is_page_call(Some(tool_name)) || page_from_result(tool_name, result).is_some() { return None; }
    if result_value(result).is_some_and(|v| v.get("draft").is_some()) { return None; }
    let (text, cut) = conversation::clip(result.trim(), 300);
    Some(if cut { format!("{text}…") } else { text.to_owned() })
}

fn call_title(call: &ChatEvent) -> &str {
    call.tool_input.as_ref().and_then(|i| i.get("title")).and_then(Value::as_str).unwrap_or_default()
}

/// O agente corrigiu a chamada no mesmo turno e a página de mesmo título saiu: a recusa anterior não vira aviso, segue
/// como chamada comum. Casa pela chamada, porque o resultado nem sempre repete o nome da ferramenta.
fn retried(title: &str, after: &[ChatEvent]) -> bool {
    let turn = || after.iter().take_while(|e| !e.reached_agent());
    turn().filter(|call| call.kind == "tool_use" && call.tool_use_id.is_some() && conversation::is_page_call(call.tool_name.as_deref()) && call_title(call) == title).any(|call| {
        turn().find(|e| e.kind == "tool_result" && e.tool_use_id == call.tool_use_id)
            .and_then(|e| page_from_result(call.tool_name.as_deref()?, e.result.as_deref()?)).is_some()
    })
}

fn natural(page: &PageRef, width: f32, reported: Option<f32>) -> f32 {
    reported.unwrap_or_else(|| {
        page.heights.iter().filter(|(_, h)| **h > 0)
            .min_by_key(|(w, _)| (**w as f32 - width).abs() as u32).map_or(FALLBACK, |(_, h)| *h as f32)
    })
}

pub fn viewport_cap(column_height: f32) -> f32 {
    if !column_height.is_finite() || column_height <= 0. { return SITE_HEIGHT as f32; }
    let raw = (column_height * VIEWPORT_RATIO).clamp(VIEWPORT_MIN, VIEWPORT_MAX);
    // Passos de 16 px evitam redimensionar o cartão a cada variação mínima da janela.
    (raw / 16.).round() * 16.
}

/// A página cresce com o conteúdo, como um trecho da resposta; só o site segue a coluna.
fn card_height_cap(live: bool, site: bool, column_height: f32) -> f32 {
    if site { return viewport_cap(column_height); }
    if live { MAX as f32 } else { STATIC_MAX }
}

/// Altura do trecho que o motor desenha de uma vez. `scale` é a da janela, e `shown` a altura da coluna da conversa.
fn slice_height(scale: f32, shown: f32) -> f32 {
    let fits = |side: f32| (side / crate::browser::frame_scale(scale).max(1.)).floor();
    fits(FRAME_MAX).min(SLICE_MAX).max(shown.ceil().min(fits(TEXTURE_MAX)))
}

pub fn frame_height_capped(page: &PageRef, width: f32, reported: Option<f32>, max_height: f32) -> f32 {
    let cap = max_height.clamp(MIN as f32, MAX as f32);
    if page.url.is_some() { return (page.height.unwrap_or(SITE_HEIGHT) as f32).clamp(MIN as f32, cap); }
    let natural = natural(page, width, reported);
    let capped = page.height.map_or(natural, |h| natural.min(h as f32));
    capped.clamp(MIN as f32, cap)
}

#[cfg(test)]
pub fn frame_height(page: &PageRef, width: f32, reported: Option<f32>) -> f32 {
    frame_height_capped(page, width, reported, MAX as f32)
}

/// Giros da roda a menos disto um do outro são o mesmo gesto: quem começou com ele continua com ele.
const WHEEL_LATCH: std::time::Duration = std::time::Duration::from_millis(400);

/// A conversa levou um giro há pouco: o próximo ainda é dela, mesmo com o cursor em cima da página.
fn wheel_latched(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_some_and(|at| now.saturating_duration_since(at) < WHEEL_LATCH)
}

/// A página rola dentro do quadro (passa do limite do cartão): só então a roda é dela.
fn scrolls_inside(page: &PageRef, width: f32, reported: Option<f32>, max_height: f32) -> bool {
    natural(page, width, reported) > frame_height_capped(page, width, reported, max_height) + 0.5
}

/// Quanto a conversa rola para mostrar `top..bottom` (px da janela) entre `from` e `to`. `start` leva ao começo da área,
/// como um link para uma seção; sem ele, só o que falta para aparecer.
fn reveal_step((top, bottom): (f32, f32), (from, to): (f32, f32), start: bool) -> f32 {
    let gap = 16.;
    if start || top < from { return top - from - gap; }
    if bottom > to { (bottom - to + gap).min(top - from - gap) } else { 0. }
}

/// Fila das páginas vivas, mais recente no fim: passou do teto, a mais antiga sai. A tela cheia ocupa uma vaga fora da
/// fila enquanto aberta: o motor dela não é de nenhum cartão.
#[derive(Default)]
pub struct Budget { order: VecDeque<String>, pinned: usize }

impl Budget {
    /// Marca `id` como usada agora; devolve quem deve fechar.
    pub fn touch(&mut self, id: &str) -> Option<String> {
        self.order.retain(|x| x != id);
        self.order.push_back(id.to_owned());
        (self.order.len() + self.pinned > LIVE_MAX).then(|| self.order.pop_front()).flatten()
    }

    /// Tela cheia abriu: reserva a vaga e devolve quem deve fechar para ela caber.
    pub fn pin(&mut self) -> Vec<String> {
        self.pinned += 1;
        let mut out = Vec::new();
        while self.order.len() + self.pinned > LIVE_MAX && let Some(old) = self.order.pop_front() { out.push(old); }
        out
    }

    pub fn unpin(&mut self) { self.pinned = self.pinned.saturating_sub(1); }

    /// Conversa trocada: a fila esvazia, a vaga da tela cheia aberta continua dela.
    pub fn clear(&mut self) { self.order.clear(); }
}

#[derive(Debug, PartialEq)]
pub enum HostMsg { Height(f32), Link(String, bool), Copy(String), Reveal { top: f32, bottom: f32, start: bool, scroll: f32 }, Presentation(super::presentation::Ask) }

/// Mensagem da página (`window.hangarHost`). Entrada não confiável: os iframes http(s) permitidos também chamam a
/// ponte. Só os quatro métodos, altura finita e positiva, link só http(s), texto a copiar.
pub fn parse_host(raw: &str) -> Option<HostMsg> {
    let message: Value = serde_json::from_str(raw).ok()?;
    let params = &message["params"];
    match message["method"].as_str()? {
        "ui/notifications/size-changed" => params["height"].as_f64().filter(|h| h.is_finite() && *h > 0.).map(|h| HostMsg::Height(h as f32)),
        "ui/open-link" => {
            let url = url::Url::parse(params["url"].as_str()?).ok()?;
            let external = params["ctrlKey"] == true || params["metaKey"] == true;
            matches!(url.scheme(), "http" | "https").then(|| HostMsg::Link(url.into(), external))
        }
        "ui/reveal" => {
            let side = |k: &str| params[k].as_f64().filter(|v| v.is_finite() && *v >= 0.).map(|v| v as f32);
            Some(HostMsg::Reveal { top: side("top")?, bottom: side("bottom")?, start: params["start"] == true, scroll: side("scroll")? })
        }
        "ui/presentation" => super::presentation::parse_ask(params).map(HostMsg::Presentation),
        "ui/copy" => params["text"].as_str().map(|text| HostMsg::Copy(text.to_owned())),
        _ => None,
    }
}

/// Exceções que a página lançou numa vida do motor, para o diário: só o código e a contagem, nunca a mensagem.
pub(super) fn exceptions_line(count: u32) -> Value {
    json!({"evento": "page.exceptions", "nivel": "aviso", "codigo": "page_exception", "quantidade": count})
}

/// Evento `page` ilegível: o mesmo registro do Expo para quadro do SSE que não abriu.
pub(super) fn invalid_event_line() -> Value {
    json!({"evento": "sse.quadro_falhou", "nivel": "erro", "tela": "chat", "codigo": "page"})
}

/// Manda a contagem de exceções da página ao diário quando o motor cai, uma linha por vida.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) struct ErrorTally { pub(super) engine: Rc<Engine>, pub(super) api: Api, pub(super) runtime: Arc<Runtime> }

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Drop for ErrorTally {
    fn drop(&mut self) {
        let count = self.engine.page_exceptions();
        if count == 0 { return; }
        // Pelo mesmo caminho das falhas de pedido: só a entrada do dono, uma vez a cada 30 s por servidor e código.
        let _runtime = self.runtime.enter();
        crate::api::diary::screen_line(&self.api, exceptions_line(count));
    }
}

/// `alert`/`confirm`/`prompt` aberto na página, respondido pela caixa desenhada sobre ela.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) struct PageDialog { dialog: crate::browser::model::Dialog, input: Option<Entity<InputState>>, failed: Option<String>, focus: FocusHandle }

/// A caixa do diálogo sobre a página, no estilo da do painel; cobre a página para o clique não ir a ela. `answer`
/// recebe `true` no OK e `false` no Cancelar ou no Esc.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) fn dialog_box(id: &str, d: &PageDialog, answer: impl Fn(&bool, &mut Window, &mut App) + 'static) -> AnyElement {
    let answer = Rc::new(answer);
    let reply = |accept: bool| { let answer = answer.clone(); move |_: &ClickEvent, window: &mut Window, cx: &mut App| answer(&accept, window, cx) };
    let (keys, field) = (answer.clone(), d.input.clone());
    let title = tr(if d.dialog.kind == "alert" { "browser_dialog_says" } else { "browser_dialog_asks" });
    let card = v_flex().id(SharedString::from(format!("page-dialog-{id}"))).w_full().max_w(px(420.)).max_h_full().overflow_y_scroll()
        .gap_2().px_3().py(px(8.)).rounded(px(8.)).role(Role::AlertDialog).track_focus(&d.focus)
        .on_key_down(move |event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
            "escape" => { cx.stop_propagation(); keys(&false, window, cx); }
            // Enter no campo do `prompt` confirma com o texto, como o OK; nos botões, cada um responde por si.
            "enter" if field.as_ref().is_some_and(|f| f.read(cx).focus_handle(cx).is_focused(window)) => {
                cx.stop_propagation();
                keys(&true, window, cx);
            }
            _ => {}
        })
        .bg(theme::surface()).border_1().border_color(theme::warning().opacity(0.4))
        .child(div().text_size(px(11.)).text_color(theme::muted()).child(title))
        .child(div().text_size(px(13.)).whitespace_normal().child(d.dialog.message.clone()))
        .children(d.input.as_ref().map(|input| Input::new(input).small()))
        .children(d.failed.clone().map(|e| div().text_size(px(12.)).text_color(theme::danger()).whitespace_normal().child(e)))
        .child(h_flex().justify_end().gap_2()
            .when(d.dialog.kind != "alert", |el| el.child(Button::new(SharedString::from(format!("page-dialog-cancel-{id}"))).outline().small()
                .label(tr("browser_dialog_cancel")).on_click(reply(false))))
            .child(Button::new(SharedString::from(format!("page-dialog-ok-{id}"))).primary().small().label(tr("browser_dialog_ok")).on_click(reply(true))));
    div().absolute().inset_0().flex().items_center().justify_center().p_2().bg(hsla(0., 0., 0., 0.25)).occlude().child(card).into_any_element()
}

/// Quem pintou a página neste quadro.

/// Quem pintou a página neste quadro. A lista não pinta linha fora da tela: quem estava no quadro anterior e não
/// voltou neste esconde o motor e fica "fora", e a página estacionada só recarrega depois de ter saído e voltado.
#[derive(Default)]
pub struct Paint {
    now: RefCell<Vec<(String, Option<Weak<Engine>>)>>,
    before: RefCell<Vec<(String, Option<Weak<Engine>>)>>,
    away: RefCell<HashSet<String>>,
}

impl Paint {
    fn mark(&self, id: &str, engine: Option<&Rc<Engine>>) { self.now.borrow_mut().push((id.to_owned(), engine.map(Rc::downgrade))); }

    /// Canvas antes (`start`) e depois da lista da conversa.
    pub fn edge(this: &Rc<Self>, start: bool) -> impl IntoElement {
        let paint = this.clone();
        canvas(|_, _, _| {}, move |_, _, _, _| if start { paint.now.borrow_mut().clear() } else { paint.end() }).absolute().size_0()
    }

    fn end(&self) {
        let now = self.now.borrow();
        for (id, engine) in self.before.borrow().iter().filter(|(id, _)| !now.iter().any(|(n, _)| n == id)) {
            if let Some(engine) = engine.as_ref().and_then(Weak::upgrade) { engine.pause(); }
            self.away.borrow_mut().insert(id.clone());
        }
        drop(now);
        self.before.swap(&self.now);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ViewState { Loading, Ready, Error, Expired }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Miss { NoImage, Expired, Other }

/// O 404 da página traz o motivo no código; sem ele é erro comum.
pub(super) fn miss(status: Option<u16>, code: Option<&str>) -> Miss {
    match (status, code) {
        (Some(404), Some("erro_pagina_sem_imagem")) => Miss::NoImage,
        (Some(404), Some("erro_pagina_expirou")) => Miss::Expired,
        _ => Miss::Other,
    }
}

/// Tela cheia só com a página à vista. Site sem página viva só abre no navegador, e sem imagem não há o que ampliar.
fn expandable(state: ViewState, live: bool, site: bool, no_image: bool) -> bool {
    state == ViewState::Ready && !no_image && (live || !site)
}

/// Tecla para a página viva. O Chromium sem janela tem área de transferência própria: colar lê a do sistema e digita.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) fn forward_key(engine: &Engine, k: &Keystroke, cx: &App) {
    let paste = (k.modifiers.control && !k.modifiers.alt && k.key == "v") || (k.modifiers.shift && k.key == "insert");
    match paste.then(|| cx.read_from_clipboard().and_then(|item| item.text())).flatten() {
        Some(text) => engine.insert_text(&text),
        None => engine.key(true, k),
    }
}

/// Ponteiro para a página viva, em pontos a partir do canto dela. `pressed`: o botão desceu nela.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) fn forward_pointer(running: Option<&Running>, pressed: &mut bool, kind: Pointer, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
    match kind {
        Pointer::Down => *pressed = true,
        // Soltura de um arrasto que não começou nesta página não é dela.
        Pointer::Up if !std::mem::take(pressed) => return,
        _ => {}
    }
    if let Some(running) = running { running.engine.pointer(kind, at, clicks, modifiers); }
}

/// Motor vivo da página e o laço que lê os eventos dele; caem juntos.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) struct Running {
    pub(super) engine: Rc<Engine>, pub(super) _drain: Task<()>, pub(super) framed: bool, pub(super) theme_sent: Option<ThemeKey>,
    pub(super) at: Option<String>,
    pub(super) dialog: Option<PageDialog>,
    pub(super) _tally: Option<ErrorTally>,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Running {
    /// Quadro novo: vai para a textura (no Windows é aqui) e conta como visto só quando a janela desenhar, para o que chega
    /// antes esperar e só o último ser decodificado. Devolve se é o primeiro e se a textura mudou.
    pub(super) fn frame_arrived(&mut self, window: AnyWindowHandle, cx: &mut App) -> (bool, bool) {
        let first = !std::mem::replace(&mut self.framed, true);
        let replaced = self.engine.texture_replaced();
        let engine = Rc::downgrade(&self.engine);
        let _ = cx.update_window(window, move |_, window, _| {
            window.on_next_frame(move |_, _| if let Some(engine) = engine.upgrade() { engine.frame_seen() });
        });
        (first, replaced)
    }

    /// Diálogo do estado novo da página; o campo do `prompt` nasce com o texto sugerido e recebe o foco (sem campo, a
    /// caixa), para o Esc e a digitação chegarem nela. Devolve se mudou.
    pub(super) fn set_dialog(&mut self, dialog: Option<crate::browser::model::Dialog>, window: AnyWindowHandle, cx: &mut App) -> bool {
        if self.dialog.as_ref().map(|d| &d.dialog) == dialog.as_ref() { return false; }
        self.dialog = dialog.map(|dialog| {
            let default = dialog.default.clone();
            let input = (dialog.kind == "prompt").then(|| cx.update_window(window, |_, window, cx| cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(default, window, cx);
                input
            })).ok()).flatten();
            let focus = cx.focus_handle();
            let target = input.as_ref().map_or_else(|| focus.clone(), |input| input.read(cx).focus_handle(cx));
            let _ = cx.update_window(window, |_, window, cx| window.focus(&target, cx));
            PageDialog { dialog, input, failed: None, focus }
        });
        true
    }

    /// Resposta da pessoa; a caixa sai quando a página avisa que o diálogo fechou.
    pub(super) fn answer_dialog(&self, accept: bool, cx: &App) -> Option<impl std::future::Future<Output = Result<(), String>> + 'static + use<>> {
        let d = self.dialog.as_ref()?;
        let text = (accept && d.dialog.kind == "prompt").then(|| d.input.as_ref().map(|i| i.read(cx).value().to_string()).unwrap_or_default());
        Some(self.engine.answer_dialog(accept, text.as_deref()))
    }

    /// Falha da resposta fica na caixa, que continua aberta para tentar de novo.
    pub(super) fn dialog_failed(&mut self, error: &str) {
        if let Some(d) = &mut self.dialog { d.failed = Some(tr("browser_dialog_failed").replace("{e}", error)); }
    }

    /// Entrega o tema do app e a cor de fundo sólida à página quando mudaram desde o último envio; fonte embutida nova vai antes.
    pub(super) fn push_theme(&mut self, bg: Option<(u8, u8, u8)>) {
        let key = theme_key(bg);
        if self.theme_sent == Some(key) { return; }
        if self.theme_sent.is_none_or(|sent| sent.bg != key.bg || sent.dark != key.dark) {
            self.engine.set_page_style(crate::browser::PageStyle { background: key.bg, dark: Some(key.dark) });
        }
        if self.theme_sent.is_none_or(|sent| sent.font != key.font) && let Some(faces) = embedded_faces(key.font) {
            self.engine.evaluate(faces);
        }
        self.engine.evaluate(&theme_script(key));
        self.theme_sent = Some(key);
    }
}

struct PageView {
    page: PageRef,
    /// Id da chamada, que é o da linha na lista: a altura nova remede só ela.
    row: String,
    state: ViewState,
    /// Viva (Linux com Chromium); `false` é a imagem estática do servidor.
    live: bool,
    /// Pedido ou motor nascendo: não pede de novo.
    busy: bool,
    html: Option<Rc<str>>,
    reported: Option<f32>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    running: Option<Running>,
    /// Saiu do orçamento: mostra o último quadro até voltar à tela.
    parked: bool,
    last_frame: Option<Arc<RenderImage>>,
    /// Que trecho da página o último quadro mostra: onde começa e a altura.
    last_slice: (f32, f32),
    /// Imagem estática, o tema (escuro?) e a largura do servidor em que foi tirada.
    shot: Option<(bool, u32, Arc<RenderImage>)>,
    no_image: bool,
    focus: FocusHandle,
    gesture: Option<Instant>,
    origin: Rc<Cell<Point<Pixels>>>,
    /// Parte do cartão que a janela mostrou na última pintura.
    seen: Rc<Cell<(f32, f32)>>,
    /// O cartão rola por dentro, em vez de acompanhar a rolagem da conversa.
    inside: Cell<bool>,
    /// O botão desceu nesta página: só ela recebe a soltura de fora.
    pressed: bool,
    /// Recolhida: só o cabeçalho, sem motor nem quadro guardado, para liberar memória e CPU.
    collapsed: bool,
    /// Site local de sessão de outra máquina: (origem de lá, origem do repasse aqui). A mesma nos dois lados quando o
    /// repasse descobriu que a máquina é esta.
    tunnel: Option<(String, String)>,
    /// Motivo do erro do cartão, quando o app sabe (o repasse que não abriu).
    error: Option<String>,
}

impl PageView {
    /// O endereço que o Chromium desta máquina abre: na origem do repasse, quando há.
    fn local_url(&self, url: &str) -> String {
        self.tunnel.as_ref().map_or_else(|| url.to_owned(), |(there, here)| swap_origin(url, there, here))
    }

    /// O endereço na máquina da sessão: o que o cartão mostra e guarda, e o que o painel com o SOCKS dela abre.
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
    fn remote_url(&self, url: &str) -> String {
        self.tunnel.as_ref().map_or_else(|| url.to_owned(), |(there, here)| swap_origin(url, here, there))
    }

    /// As imagens da visão que sai, para o atlas soltar.
    fn images(&mut self) -> impl Iterator<Item = Arc<RenderImage>> + use<> {
        self.last_frame.take().into_iter().chain(self.shot.take().map(|(_, _, image)| image))
    }
}

/// O atlas só solta textura a pedido. A janela que está desenhando sai da lista do App: solta depois, quando voltou.
fn release(images: Vec<Arc<RenderImage>>, cx: &mut App) {
    if images.is_empty() { return; }
    cx.defer(move |cx| for image in images { cx.drop_image(image, None); });
}

pub struct Pages {
    views: HashMap<String, PageView>,
    budget: Budget,
    pub paint: Rc<Paint>,
    window: AnyWindowHandle,
    /// Largura do cartão no último desenho: escolhe a altura medida mais próxima e a imagem.
    width: Rc<Cell<f32>>,
    /// Último giro da roda que a conversa levou: enquanto ele é recente, a página não fica com a roda.
    pub wheel_latch: Rc<Cell<Option<std::time::Instant>>>,
    live: bool,
    /// Chromium já de pé para a conversa aberta, que tem página.
    #[cfg(target_os = "linux")]
    warm: Option<crate::browser::Warm>,
}

impl Pages {
    pub fn new(window: AnyWindowHandle) -> Self {
        let live = cfg!(any(target_os = "linux", target_os = "windows")) && Engine::available().is_ok();
        Self {
            views: HashMap::new(), budget: Budget::default(), paint: Rc::default(), window, width: Rc::new(Cell::new(COLUMN)), wheel_latch: Rc::default(), live,
            #[cfg(target_os = "linux")]
            warm: None,
        }
    }

    /// Sobe o Chromium das páginas sob demanda, na escala nativa da janela, enquanto um cartão `html_render` visível busca seu HTML.
    #[cfg(target_os = "linux")]
    fn warm_on_demand(&mut self, scale: f32, cx: &App) {
        if !self.live || self.warm.is_some() { return; }
        match Engine::warm_pages(scale, cx) {
            Ok(warm) => self.warm = Some(warm),
            Err(error) => eprintln!("[pagina] Chromium não subiu antes da página: {error}"),
        }
    }

    /// Solta a alça pré-aquecida quando não há cartão `html_render` carregando: os motores ativos seguram o próprio
    /// `Rc<Browser>` e, quando o último cai, o grace period o mantém vivo por alguns segundos.
    fn release_warm_if_idle(&mut self) {
        #[cfg(target_os = "linux")]
        {
            // HTML já chegou e o motor ainda não nasceu também é carregando: o motor sobe no próximo desenho.
            let loading_page = self.views.values().any(|v| v.live && v.page.url.is_none() && !v.collapsed && !v.parked
                && (v.busy || (v.html.is_some() && v.running.is_none())));
            if !loading_page { self.warm = None; }
        }
    }

    /// Conversa trocada ou recarregada: nada da anterior é reaproveitado (a página pode ter expirado). Os motores caem
    /// junto com as visões, mas o processo `chromium-pages` fica retido por um grace period curto para evitar cold start.
    pub fn clear(&mut self, cx: &mut App) {
        #[cfg(target_os = "linux")]
        Engine::hold_pages_idle(cx);
        release(self.views.values_mut().flat_map(PageView::images).collect(), cx);
        self.views.clear();
        self.budget.clear();
        self.paint.away.borrow_mut().clear();
        #[cfg(target_os = "linux")]
        { self.warm = None; }
    }

    /// Pausa o screencast de todas as páginas vivas e libera o processo ocioso (ex.: janela escondida na bandeja).
    pub fn hide_all(&self) {
        #[cfg(target_os = "linux")]
        Engine::drop_pages_idle();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        for view in self.views.values() {
            if let Some(running) = &view.running {
                running.engine.hide();
            }
        }
    }

    /// Este computador desenha a página viva; sem motor, só a imagem que o servidor tira.
    pub fn live(&self) -> bool { self.live }

    /// Tela cheia fechou: a vaga dela volta para os cartões.
    pub fn unpin(&mut self) {
        self.budget.unpin();
        self.release_warm_if_idle();
    }

    /// Conversa refeita: sai quem não tem mais linha.
    pub fn retain_rows(&mut self, keep: impl Fn(&String) -> bool, cx: &mut App) {
        #[cfg(target_os = "linux")]
        if self.views.values().any(|v| !keep(&v.row) && v.running.is_some()) {
            Engine::hold_pages_idle(cx);
        }
        let mut gone = Vec::new();
        self.views.retain(|_, view| keep(&view.row) || { gone.extend(view.images()); false });
        release(gone, cx);
        let views = &self.views;
        self.budget.order.retain(|id| views.contains_key(id));
        self.release_warm_if_idle();
    }
}

/// Largura do cartão na pintura. Mudou: o próximo quadro redesenha, para a altura e a imagem seguirem a coluna (no
/// meio da pintura o `refresh` não vale).
fn record_width(cell: &Cell<f32>, bounds: Bounds<Pixels>, bleed: f32, window: &mut Window) {
    // A da coluna, igual para todo cartão: cada um gravando a sua, duas páginas redesenhariam sem parar.
    let width = f32::from(bounds.size.width) - 2. * bleed;
    if (cell.replace(width) - width).abs() > 0.5 { window.on_next_frame(|window, _| window.refresh()); }
}

/// Larguras em que o servidor tira a imagem (`WIDTHS` da rota `shot`).
pub(super) fn shot_width(width: f32) -> u32 {
    [360, 728, 1000].into_iter().min_by_key(|w| (*w as f32 - width).abs() as u32).unwrap_or(728)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl PageRef {
    pub(super) fn style(&self, background: Option<(u8, u8, u8)>) -> crate::browser::PageStyle {
        crate::browser::PageStyle { background, dark: (!self.own_theme).then(theme::is_dark) }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn hsla_rgb(color: Hsla) -> (u8, u8, u8) {
    let c = color.to_rgb();
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    (ch(c.r), ch(c.g), ch(c.b))
}

/// Fundo opaco atrás da página no cartão quando a superfície atrás dela já é sólida: melhora a rasterização de fontes
/// no Chromium e evita artefato de alfa reto na mistura. `own_theme` continua no branco padrão do navegador.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) fn card_background(own_theme: bool) -> Option<(u8, u8, u8)> {
    if own_theme { return Some((255, 255, 255)); }
    let a = crate::appearance::get();
    if a.busy_background() { return Some(hsla_rgb(theme::page_backdrop())); }
    if a.background == crate::appearance::Background::Plain && a.effective_reading() != crate::appearance::Reading::Sheet {
        return Some(hsla_rgb(theme::page_background()));
    }
    None
}

/// Fundo opaco do palco em tela cheia: combina com `.bg(theme::page_backdrop())` do diálogo.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) fn fullscreen_background(own_theme: bool) -> Option<(u8, u8, u8)> {
    if own_theme { Some((255, 255, 255)) } else { Some(hsla_rgb(theme::page_backdrop())) }
}

fn hex(color: Hsla) -> String {
    let c = color.to_rgb();
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    // Borda e texto apagado do tema são translúcidos: o alfa vai junto, senão a linha sai pesada.
    if c.a >= 1. { format!("#{:02x}{:02x}{:02x}", ch(c.r), ch(c.g), ch(c.b)) } else { format!("#{:02x}{:02x}{:02x}{:02x}", ch(c.r), ch(c.g), ch(c.b), ch(c.a)) }
}

/// Script que põe na página uma fonte embutida no app: o Chromium dela só conhece as instaladas, e sem isto cairia na
/// do sistema, destoando do texto ao lado. Cada fonte entra uma vez por documento.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn font_script(family: &str, faces: &[(&[u8], &str, &str, &str)]) -> String {
    use base64::Engine as _;
    let css: String = faces.iter().map(|(bytes, format, weight, style)| format!(
        "@font-face{{font-family:\"{family}\";font-weight:{weight};font-style:{style};src:url(data:font/{format};base64,{})}}",
        base64::engine::general_purpose::STANDARD.encode(bytes))).collect();
    let id = serde_json::to_string(&format!("hangar-font-{family}")).unwrap_or_default();
    format!("(()=>{{if(document.getElementById({id}))return;const s=document.createElement('style');s.id={id};s.textContent={};document.head.appendChild(s)}})()",
        serde_json::to_string(&css).unwrap_or_default())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
static GEIST_FACES: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| font_script(theme::SANS, &[
    (crate::embedded_fonts::GEIST_REGULAR, "ttf", "400", "normal"),
    (crate::embedded_fonts::GEIST_MEDIUM, "ttf", "500", "normal"),
    (crate::embedded_fonts::GEIST_SEMIBOLD, "ttf", "600", "normal"),
    (crate::embedded_fonts::GEIST_BOLD, "ttf", "700", "normal"),
    (crate::embedded_fonts::GEIST_ITALIC, "ttf", "400", "italic")]));

/// A variável, num arquivo só e menor que os TTFs que o app desenha.
#[cfg(any(target_os = "linux", target_os = "windows"))]
static INTER_FACES: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| font_script(theme::INTER, &[
    (include_bytes!("../../assets/fonts/inter/InterVariable.woff2"), "woff2", "100 900", "normal"),
    (include_bytes!("../../assets/fonts/inter/InterVariable-Italic.woff2"), "woff2", "100 900", "italic")]));

#[cfg(any(target_os = "linux", target_os = "windows"))]
static CODE_MONO_FACES: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| font_script(theme::CODE_MONO, &[
    (crate::embedded_fonts::JETBRAINS_MONO_REGULAR, "ttf", "400", "normal")]));

/// Fonte embutida que a família pede; instalada o Chromium já acha pelo nome.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn embedded_faces(family: &str) -> Option<&'static str> {
    match family {
        f if f == theme::SANS => Some(&GEIST_FACES),
        f if f == theme::INTER => Some(&INTER_FACES),
        // A Nerd Font da escolha Mono só existe instalada: sem ela a página cai na JetBrains Mono embutida.
        f if f == theme::CODE_MONO || f == theme::MONO => Some(&CODE_MONO_FACES),
        _ => None,
    }
}

/// Família da conversa como string CSS: nome de fonte instalada pode trazer aspas ou barra.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn font_stack(family: &str) -> String {
    let quoted = format!("\"{}\"", family.replace('\\', "\\\\").replace('"', "\\\""));
    let fallback = if family == theme::MONO { format!(", \"{}\"", theme::CODE_MONO) } else { String::new() };
    format!("{quoted}{fallback}, system-ui, sans-serif")
}

/// Variáveis das cores do app que a página recebe, na ordem de `palette`. O que o app não tem (`--chart-2` a
/// `--chart-6`) fica com o padrão do esquema que o servidor guardou na página.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const PALETTE_VARS: [&str; 12] = ["--foreground", "--muted-foreground", "--surface", "--border", "--accent",
    "--accent-foreground", "--danger", "--warning", "--success", "--code-background", "--info", "--chart-1"];

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn palette() -> [Hsla; 12] {
    // `--surface` (e `--card`) é a caixa da conversa; `theme::surface()` é a barra lateral, preta no tema de contraste.
    // Opaca: sob a página já há fundo liso.
    [theme::text(), theme::muted(), theme::boxed().alpha(1.), theme::border(), theme::accent(), theme::on_accent(),
        theme::danger(), theme::warning(), theme::success(), theme::inset().alpha(1.), theme::info(), theme::accent()]
}

/// O que o script do tema lê do app: chave igual, script igual, sem montá-lo a cada quadro.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[derive(Clone, Copy, PartialEq)]
pub(super) struct ThemeKey { surface: (u8, u8, u8), dark: bool, colors: [Hsla; 12], font: &'static str, text: (f32, f32), bg: Option<(u8, u8, u8)> }

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn theme_key(bg: Option<(u8, u8, u8)>) -> ThemeKey {
    let look = crate::appearance::get();
    let surface = bg.unwrap_or_else(|| {
        let base = theme::page_background();
        hsla_rgb(if look.effective_reading() == crate::appearance::Reading::Sheet { base.blend(theme::sheet()) } else { base })
    });
    ThemeKey { surface, dark: theme::is_dark(), colors: palette(), font: look.font.family(), text: super::scaled_metrics(false), bg }
}

// O HTML pode fixar a cor do texto sem pintar o fundo. A folha do Hangar é refeita a cada
// troca de tema, então a correção não altera o estilo do autor nem sobrevive à troca.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const PAGE_CONTRAST: &str = r#"(()=>{
    const sheet=document.getElementById("hangar-theme")?.sheet, body=document.body;
    if(!sheet||!body)return;
    const plain="rgb("+backdrop.join(", ")+")";
    body.__hangarPaintObserver?.disconnect();
    for(const el of body.querySelectorAll("[data-hangar-painted]"))el.removeAttribute("data-hangar-painted");
    const painted=el=>{
        const s=getComputedStyle(el);
        return s.backgroundImage!=="none"||!/(?:^rgba\(.+,|\/)\s*0\)$/.test(s.backgroundColor);
    };
    const root=document.documentElement;
    delete root.dataset.hangarSolid;
    // Página que se declara transparente: com `color-scheme: dark` o Chromium pinta o cinza dele, não a cor da conversa.
    // Sem `!important`: a página que troca o próprio fundo depois continua vencendo.
    if(solid&&!painted(root)&&!painted(body)){
        root.dataset.hangarSolid="";
        sheet.insertRule("html[data-hangar-solid]{background-color:"+plain+"}",sheet.cssRules.length);
    }
    // Servidor antigo pinta o `html` com o nosso `--background`: sobre a Folha ou a Textura, a conversa tem de aparecer.
    if(!solid)for(const [el,name] of [[root,"html"],[body,"html body"]]){
        if(getComputedStyle(el).backgroundColor===plain)sheet.insertRule(name+"{background-color:transparent!important}",sheet.cssRules.length);
    }
    // A cor da conversa, que é o nosso `--background`, não conta como fundo escolhido pela página.
    const chosen=el=>{const s=getComputedStyle(el);return painted(el)&&(s.backgroundImage!=="none"||s.backgroundColor!==plain)};
    if(chosen(root)||chosen(body))return;
    const rgb=getComputedStyle(body).color.match(/^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/);
    if(!rgb)return;
    const alpha=Number(rgb[4]??1);
    if(!alpha)return;
    const luminance=channels=>{
        const [r,g,b]=channels.map(x=>x/255).map(x=>x<=0.04045?x/12.92:((x+0.055)/1.055)**2.4);
        return 0.2126*r+0.7152*g+0.0722*b;
    };
    const bg=luminance(backdrop);
    const text=luminance(backdrop.map((c,i)=>alpha*rgb[i+1]+(1-alpha)*c));
    if((Math.max(bg,text)+0.05)/(Math.min(bg,text)+0.05)>=4.5)return;
    // A caixa que pinta o próprio fundo pode depender da cor herdada do corpo.
    const protect=nodes=>{
        const inherited=getComputedStyle(body).color, boxes=[];
        for(const el of nodes)if(painted(el)&&getComputedStyle(el).color===inherited)boxes.push(el);
        for(const el of boxes)el.setAttribute("data-hangar-painted","");
    };
    protect(body.querySelectorAll("*"));
    body.__hangarPaintObserver=new MutationObserver(records=>{
        const changed=new Set();
        for(const record of records){
            const roots=record.type==="attributes"?[record.target]:record.addedNodes;
            for(const el of roots)if(el.nodeType===1){
                if(el!==body)changed.add(el);
                for(const child of el.querySelectorAll("*"))changed.add(child);
            }
        }
        for(const el of changed)el.removeAttribute("data-hangar-painted");
        if(changed.size)protect(changed);
    });
    body.__hangarPaintObserver.observe(body,{childList:true,subtree:true,attributeFilter:["class","style"]});
    sheet.insertRule(":where([data-hangar-painted]){color:"+rgb[0]+"}",sheet.cssRules.length);
    sheet.insertRule("html body{color:"+foreground+"!important}",sheet.cssRules.length);
})()"#;

/// Script que entrega o tema do app à página, nos nomes de variável da spec.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn theme_script(key: ThemeKey) -> String {
    let mut vars: serde_json::Map<String, Value> = PALETTE_VARS.into_iter().zip(key.colors).map(|(name, c)| (name.to_owned(), hex(c).into())).collect();
    let solid = key.bg.is_some();
    let (r, g, b) = key.surface;
    // Sempre a cor real, porque a página também a usa em texto; o fundo dela quem abre é o `PAGE_CONTRAST`.
    vars.insert("--background".into(), format!("#{r:02x}{g:02x}{b:02x}").into());
    // A da conversa em Aparência: a página fica na mesma letra da resposta ao lado.
    vars.insert("--font-sans".into(), font_stack(key.font).into());
    vars.insert("--font-size".into(), format!("{}px", key.text.0).into());
    vars.insert("--line-height".into(), format!("{}", key.text.1).into());
    vars.insert("--font-mono".into(), format!("\"{}\", ui-monospace, monospace", theme::MONO).into());
    let params = json!({"theme": if key.dark { "dark" } else { "light" }, "styles": {"variables": vars}});
    let foreground = hex(key.colors[0]);
    format!("(()=>{{const backdrop=[{r},{g},{b}],solid={solid},foreground='{foreground}';window.__hangarApply?.({params});{PAGE_CONTRAST}}})()")
}

impl Hangar {
    /// Página publicada no lugar da chamada `html_render`, quando o resultado pareado traz `hangar_page`.
    pub(super) fn tool_page(&self, tool: Tool) -> Option<PageRef> {
        let call = &self.chat.events[tool.call];
        page_from_result(call.tool_name.as_deref()?, self.chat.events[tool.result?].result.as_deref()?)
    }

    /// Chamada de página já respondida sem página: aviso visível com o que veio, nunca a chamada genérica calada.
    /// Ainda rodando (sem resultado) fica com o cartão comum.
    pub(super) fn render_page_failure(&self, tool: Tool) -> Option<AnyElement> {
        let call = &self.chat.events[tool.call];
        let result = self.chat.events[tool.result?].result.clone().unwrap_or_default();
        let received = page_failure(call.tool_name.as_deref()?, &result)?;
        let title = call_title(call).to_owned();
        if retried(&title, &self.chat.events[tool.call + 1..]) { return None; }
        Some(v_flex().id(SharedString::from(format!("page-failed-{}", call.id))).py(px(12.)).gap_1().role(Role::Alert)
            .child(div().text_size(px(13.)).text_color(theme::warning()).whitespace_normal().child(tr_shared("page_error", &[("title", &title)])))
            .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(received))
            .into_any_element())
    }

    fn remeasure_page(&mut self, id: &str) {
        let Some(row) = self.pages.views.get(id).map(|v| v.row.clone()) else { return };
        if let Some(i) = self.row_ids.iter().position(|r| *r == row) { self.list_state.remeasure_items(i..i + 1); }
    }

    /// Teto da coluna mudou: remede só as linhas com site vivo aberto e redesenha a conversa quando houver alguma.
    pub(super) fn remeasure_live_pages(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<String> = self.pages.views.values()
            .filter(|v| v.live && v.page.url.is_some() && !v.collapsed)
            .map(|v| v.row.clone())
            .collect();
        let mut changed = false;
        for row in rows {
            if let Some(i) = self.row_ids.iter().position(|r| *r == row) {
                self.list_state.remeasure_items(i..i + 1);
                changed = true;
            }
        }
        if changed { self.redraw(panes::Area::Conversation, cx); }
    }

    fn page_failed(&mut self, id: &str, error: &Failure) {
        let Some(view) = self.pages.views.get_mut(id) else { return };
        view.busy = false;
        match miss(error.status, error.code.as_deref()) {
            Miss::NoImage => { view.no_image = true; view.state = ViewState::Ready; }
            Miss::Expired => view.state = ViewState::Expired,
            Miss::Other => { eprintln!("[pagina] {id}: {}", error.detail); view.state = ViewState::Error; }
        }
        self.pages.release_warm_if_idle();
    }

    /// Busca o que falta para a página aparecer: o HTML e o motor (viva) ou a imagem no tema atual (estática).
    fn drive_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        let width = self.pages.width.get();
        let remote = self.session_is_remote();
        let Some(view) = self.pages.views.get_mut(id) else { return };
        if view.busy || matches!(view.state, ViewState::Error | ViewState::Expired) { return; }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if view.live {
            if view.html.is_none() && view.page.url.is_none() {
                view.busy = true;
                #[cfg(target_os = "linux")]
                self.pages.warm_on_demand(self.display_scale, cx);
                let (page_id, name) = (id.to_owned(), key.name.clone());
                let task = self.runtime.spawn(async move { api.page(&name, &page_id, &[], &[("raw", "1")]).await });
                let id = id.to_owned();
                cx.spawn(async move |this, cx| {
                    let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
                    let _ = this.update(cx, |this, cx| {
                        match result {
                            Ok(bytes) => if let Some(view) = this.pages.views.get_mut(&id) {
                                view.busy = false;
                                view.html = Some(String::from_utf8_lossy(&bytes).into());
                            },
                            Err(error) => this.page_failed(&id, &error),
                        }
                        this.remeasure_page(&id);
                        cx.notify();
                    });
                }).detach();
            } else if view.running.is_none() && !view.parked {
                let forward = view.page.url.clone().filter(|_| remote && view.tunnel.is_none())
                    .and_then(|site| loopback_site(&site).map(|(port, host)| (site, port, host)));
                match forward {
                    Some((site, port, host)) => self.forward_site(id, site, port, host, cx),
                    None => self.start_page_engine(id, cx),
                }
            }
            return;
        }
        // Site sem página viva: o cartão só abre o endereço, nada a buscar.
        if view.page.url.is_some() { view.state = ViewState::Ready; return; }
        let dark = theme::is_dark();
        let bucket = shot_width(width);
        if view.no_image || view.shot.as_ref().is_some_and(|(d, w, _)| *d == dark && *w == bucket) { return; }
        view.busy = true;
        let (page_id, name, w) = (id.to_owned(), key.name.clone(), bucket.to_string());
        let task = self.runtime.spawn(async move {
            let bytes = api.page(&name, &page_id, &["shot"], &[("theme", if dark { "dark" } else { "light" }), ("width", &w)]).await?;
            Ok::<_, Failure>(tokio::task::spawn_blocking(move || media::decode(&bytes, 4096, 8192, None)).await.ok().flatten())
        });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(image) => if let Some(view) = this.pages.views.get_mut(&id) {
                        view.busy = false;
                        match image {
                            Some(image) => {
                                if let Some((_, _, old)) = view.shot.replace((dark, bucket, image)) { cx.drop_image(old, None); }
                                view.state = ViewState::Ready;
                            }
                            None => view.state = ViewState::Error,
                        }
                    },
                    Err(error) => this.page_failed(&id, &error),
                }
                this.remeasure_page(&id);
                cx.notify();
            });
        }).detach();
    }

    /// Abre o motor da página sem travar a janela: o cartão mostra o carregando, na altura reservada, até ele chegar.
    /// Falhou, a página cai para a imagem.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn start_page_engine(&mut self, id: &str, cx: &mut Context<Self>) {
        let (handle, width) = (self.pages.window, self.pages.width.get());
        let Some(view) = self.pages.views.get_mut(id) else { return };
        let width = width + 2. * bleed(&view.page);
        let (url, html) = (view.page.url.as_deref().map(|url| view.local_url(url)), view.html.clone());
        if url.is_none() && html.is_none() { return; }
        // Tema próprio nasce no branco; seguindo o app, usa o fundo sólido do cartão quando há superfície opaca atrás.
        let style = view.page.style(card_background(view.page.own_theme));
        view.busy = true;
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            // Sem limite: o motor manda com `try_send` e quadro perdido não volta.
            let (events, received) = async_channel::unbounded();
            let starter = handle.update(cx, |_, window, cx| Engine::prepare(window, cx)).map_err(|e| e.to_string()).and_then(|r| r);
            let engine = match (starter, url) {
                (Ok(starter), Some(url)) => starter.start_url(url, events).await,
                (Ok(starter), None) => starter.start_page(html.unwrap_or_else(|| "".into()), width, style, events).await,
                (Err(error), _) => Err(error),
            }.map(Rc::new);
            // Cartão que saiu ou recolheu no meio: o motor cai em `page_engine_ready` e fecha alvo e contexto.
            let _ = this.update(cx, |this, cx| this.page_engine_ready(id, engine, received, cx));
        }).detach();
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn page_engine_ready(&mut self, id: String, engine: Result<Rc<Engine>, String>, received: async_channel::Receiver<crate::browser::Event>, cx: &mut Context<Self>) {
        let (api, runtime) = (self.session_api(), self.runtime.clone());
        let Some(view) = self.pages.views.get_mut(&id) else { self.pages.release_warm_if_idle(); return };
        view.busy = false;
        // Recolhida enquanto o motor nascia: ele cai aqui mesmo.
        if view.collapsed { self.pages.release_warm_if_idle(); return; }
        let engine = match engine {
            Ok(engine) => engine,
            Err(error) => {
                eprintln!("[pagina] motor da página {id} falhou: {error}");
                view.live = false;
                self.pages.release_warm_if_idle();
                cx.notify();
                return;
            }
        };
        let owner = id.clone();
        let drain = cx.spawn(async move |this, cx| {
            while let Ok(event) = received.recv().await {
                if this.update(cx, |this, cx| this.page_event(&owner, event, cx)).is_err() { break; }
            }
        });
        let tally = api.map(|api| ErrorTally { engine: engine.clone(), api, runtime });
        let mut running = Running { engine, _drain: drain, framed: false, theme_sent: None, at: None, dialog: None, _tally: tally };
        // Tema e fontes entram antes do primeiro quadro do screencast: evita o segundo layout e o flash do tema padrão.
        if !view.page.own_theme && view.page.url.is_none() {
            running.push_theme(card_background(false));
        }
        view.running = Some(running);
        view.state = ViewState::Ready;
        self.pages.release_warm_if_idle();
        if let Some(old) = self.pages.budget.touch(&id) { self.park_page(&old, cx); }
        cx.notify();
    }

    /// Fora do orçamento: guarda a tela atual como imagem e fecha o motor (o `Drop` fecha alvo e contexto).
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn park_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let slice = slice_height(self.display_scale, self.panes.column_height.get());
        let Some(view) = self.pages.views.get_mut(id) else { return };
        let Some(running) = view.running.take() else { return };
        view.parked = true;
        view.last_slice = (running.engine.card_top(), slice);
        self.pages.paint.away.borrow_mut().remove(id);
        let shot = running.engine.cdp().call("Page.captureScreenshot", json!({"format": "png"}));
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            use base64::Engine as _;
            use futures::future::{Either, select};
            // Página escondida que não responde não segura o motor fora do orçamento: cai sem o último quadro.
            let timer = cx.background_executor().timer(PARK_SHOT);
            let reply = match select(std::pin::pin!(shot), std::pin::pin!(timer)).await { Either::Left((reply, _)) => reply.ok(), Either::Right(_) => None };
            // Página alta passa de 20 MB decodificada: fora da linha da interface.
            let frame = cx.background_executor().spawn(async move {
                let bytes = base64::engine::general_purpose::STANDARD.decode(reply?["data"].as_str().unwrap_or("")).ok()?;
                media::decode(&bytes, 4096, 8192, None)
            }).await;
            drop(running);
            let _ = this.update(cx, |this, cx| {
                if let Some(view) = this.pages.views.get_mut(&id) && let Some(old) = std::mem::replace(&mut view.last_frame, frame) {
                    cx.drop_image(old, None);
                }
                cx.notify();
            });
        }).detach();
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn page_event(&mut self, id: &str, event: crate::browser::Event, cx: &mut Context<Self>) {
        let Some(view) = self.pages.views.get_mut(id) else { return };
        match event {
            crate::browser::Event::Frame => {
                let Some(running) = &mut view.running else { return };
                let (first, replaced) = running.frame_arrived(self.pages.window, cx);
                // A página voltou a desenhar: a capa guardada ao estacionar não serve mais.
                if first && let Some(cover) = view.last_frame.take() { cx.drop_image(cover, None); }
                // Mesma textura, com o conteúdo novo: a cópia guardada da conversa já a pinta, basta a raiz redesenhar.
                // Textura nova (primeiro quadro, outro tamanho) ou sem relógio na raiz: a conversa redesenha.
                if first || replaced || !crate::motion::tick_root(cx) { self.redraw(panes::Area::Conversation, cx); }
            }
            crate::browser::Event::Host(raw) => match parse_host(&raw) {
                Some(HostMsg::Reveal { top, bottom, start, scroll }) => {
                    // Só logo depois de um gesto na página: campo com `autofocus` não puxa a conversa ao carregar.
                    if view.page.url.is_some() || view.gesture.is_none_or(|at| at.elapsed() >= GESTURE) { return; }
                    // O cartão que rola por dentro já andou `scroll`: a conversa só leva ao que falta.
                    let scrolled = if view.inside.get() { scroll } else { 0. };
                    let (top, bottom) = ((top - scrolled).clamp(0., MAX as f32), (bottom - scrolled).clamp(0., MAX as f32));
                    let at = f32::from(view.origin.get().y);
                    let area = self.list_state.viewport_bounds();
                    let step = reveal_step((at + top, at + bottom), (f32::from(area.top()), f32::from(area.bottom())), start);
                    self.scroll_conversation(step, cx);
                }
                Some(HostMsg::Height(height)) => {
                    if let Some(running) = &view.running { running.engine.page_resized(); }
                    // Mesma altura de antes (a página estacionada que voltou): só o trecho é pedido de novo.
                    if view.reported == Some(height) { return self.redraw(panes::Area::Conversation, cx); }
                    #[cfg(target_os = "windows")]
                    crate::browser::frames::trace(format_args!("página pediu altura {height}"));
                    view.reported = Some(height);
                    self.remeasure_page(id);
                    self.redraw(panes::Area::Conversation, cx);
                }
                // Só logo depois de um clique ou tecla na página: sozinha ela não abre o navegador.
                Some(HostMsg::Link(url, external)) if view.gesture.take().is_some_and(|at| at.elapsed() < GESTURE) => {
                    super::links::open_link_later(self.pages.window, url, external, false, cx);
                }
                // Copiar que a página não conseguiu: o mesmo prazo de gesto do link.
                Some(HostMsg::Copy(text)) if view.gesture.take().is_some_and(|at| at.elapsed() < GESTURE) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                _ => {}
            },
            // Botão "Copiar" do site no cartão, no mesmo prazo de gesto.
            crate::browser::Event::Copied(text) => if view.gesture.is_some_and(|at| at.elapsed() < GESTURE) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            },
            // Endereço atual do site, para a faixa do cartão.
            crate::browser::Event::UserInput | crate::browser::Event::Escape | crate::browser::Event::Popup(_) | crate::browser::Event::Closed
            | crate::browser::Event::NewTab(_) | crate::browser::Event::TabKey(_) | crate::browser::Event::External(_) => {}
            crate::browser::Event::State(state) => if let Some(running) = &mut view.running {
                let asked = running.set_dialog(state.dialog, self.pages.window, cx);
                if asked || running.at != state.url {
                    running.at = state.url;
                    self.redraw(panes::Area::Conversation, cx);
                }
            },
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn answer_page_dialog(&mut self, id: &str, accept: bool, cx: &mut Context<Self>) {
        let Some(call) = self.pages.views.get(id).and_then(|v| v.running.as_ref()).and_then(|r| r.answer_dialog(accept, cx)) else { return };
        let id = id.to_owned();
        cx.spawn(async move |this, cx| if let Err(error) = call.await {
            let _ = this.update(cx, |this, cx| {
                if let Some(running) = this.pages.views.get_mut(&id).and_then(|v| v.running.as_mut()) { running.dialog_failed(&error); }
                this.redraw(panes::Area::Conversation, cx);
            });
        }).detach();
    }

    /// Recolher fecha o motor sem guardar quadro; abrir de novo recarrega (o site, no último endereço visitado).
    fn toggle_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(view) = self.pages.views.get_mut(id) else { return };
        view.collapsed = !view.collapsed;
        if view.collapsed {
            #[cfg(target_os = "linux")]
            if view.running.is_some() { Engine::hold_pages_idle(cx); }
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            if let Some(running) = view.running.take() && view.page.url.is_some() && let Some(at) = running.at {
                view.page.url = Some(view.remote_url(&at));
            }
            let cover = view.last_frame.take();
            (view.parked, view.pressed) = (false, false);
            self.pages.budget.order.retain(|x| x != id);
            self.pages.paint.away.borrow_mut().remove(id);
            self.pages.release_warm_if_idle();
            release(cover.into_iter().collect(), cx);
        }
        self.remeasure_page(id);
        cx.notify();
    }

    fn retry_page(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.views.get_mut(id) {
            let shot = view.shot.take().map(|(_, _, image)| image);
            (view.state, view.busy, view.html, view.no_image) = (ViewState::Loading, false, None, false);
            (view.tunnel, view.error) = (None, None);
            view.live = self.pages.live;
            release(shot.into_iter().collect(), cx);
        }
        self.remeasure_page(id);
        cx.notify();
    }

    /// Site local de sessão de outra máquina: abre o repasse da porta (o mesmo da seção Portas) e guarda as duas origens.
    /// Enquanto isso o cartão fica carregando; a falha vira o erro do cartão, com o motivo. Sem motor, abre no navegador
    /// do sistema quando o repasse sobe.
    fn forward_site(&mut self, id: &str, site: String, port: u16, host: Option<IpAddr>, cx: &mut Context<Self>) {
        let (server, session) = (self.open_server(), self.side_key());
        let opening = self.forward_port_for(&server, port, host, session, false, cx);
        let Some(view) = self.pages.views.get_mut(id) else { return };
        let Some(opening) = opening else {
            (view.state, view.error) = (ViewState::Error, Some(tr("ports_err_network")));
            return;
        };
        view.busy = true;
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = opening.wait().await;
            let _ = this.update(cx, |this, cx| {
                let Some(view) = this.pages.views.get_mut(&id) else { return };
                view.busy = false;
                let scheme = site.split_once("://").map_or("http", |(scheme, _)| scheme);
                match result {
                    Some(Ok(local)) => view.tunnel = Some((site.clone(), format!("{scheme}://localhost:{local}"))),
                    Some(Err(crate::port_forward::OpenError::SameMachine)) => view.tunnel = Some((site.clone(), site.clone())),
                    Some(Err(error)) => (view.state, view.error) = (ViewState::Error, Some(super::ports_panel::open_text(error))),
                    // Parado antes de abrir (Parar em Portas): para o cartão é o repasse que caiu.
                    None => (view.state, view.error) = (ViewState::Error, Some(super::ports_panel::forward_text(crate::port_forward::ForwardError::Dropped))),
                }
                let outside = (!view.live && view.tunnel.is_some()).then(|| view.local_url(&site));
                if let Some(url) = outside { cx.open_url(&url); }
                this.remeasure_page(&id);
                cx.notify();
            });
        }).detach();
    }

    /// "Abrir no navegador" do site sem motor: local de sessão de outra máquina vai pelo repasse, como em Portas.
    fn open_site_outside(&mut self, id: &str, url: String, cx: &mut Context<Self>) {
        match self.session_is_remote().then(|| loopback_site(&url)).flatten() {
            Some((port, host)) => if !self.pages.views.get(id).is_some_and(|v| v.busy) { self.forward_site(id, url, port, host, cx) },
            None => cx.open_url(&url),
        }
    }

    /// Baixa a casca isolada pelo `Api` (token no cabeçalho, nunca na URL), grava numa cópia privada e a abre.
    pub(super) fn open_page_in_browser(&mut self, id: String, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        let name = key.name.clone();
        let task = self.runtime.spawn(async move {
            let bytes = api.page(&name, &id, &[], &[]).await.map_err(|error| Self::fetch_failure(&error))?;
            let path = private_copy(&format!("{}.html", composer::safe_name(&id))).map_err(|_| tr("save_failed"))?;
            tokio::task::spawn_blocking(move || std::fs::write(&path, bytes).map(|()| path)).await
                .ok().and_then(Result::ok).ok_or_else(|| tr("save_failed"))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(tr("save_failed")));
            let _ = this.update(cx, |this, cx| {
                match result.and_then(|path| url::Url::from_file_path(&path).map_err(|()| tr("save_failed"))) {
                    Ok(url) => cx.open_url(url.as_str()),
                    Err(error) => { this.action_feedback.insert(key, (error, true)); }
                }
                cx.notify();
            });
        }).detach();
    }

    /// A página na aba Navegador da sessão, pelo mesmo pedido do agente: o servidor põe o bilhete que só abre ela.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn open_page_panel(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        let (name, path) = (key.name.clone(), format!("/api/sessions/{}/pages/{id}", composer::encode_component(&key.name)));
        let request = async move { api.server_send(reqwest::Method::POST, &["sessions", &name, "nav"], Some(json!({"url": path})), 15).await };
        super::run_no_window(&self.runtime, request, cx, move |this, result, _| if let Err(error) = result {
            crate::log_line(&format!("page.open_panel_failed status={:?} code={}", error.status, error.code.as_deref().unwrap_or("-")));
            this.action_feedback.insert(key, (Self::fetch_failure(&error), true));
        });
    }

    /// Reserva uma vaga do orçamento para uma página fora da conversa; quem reserva devolve com `Pages::unpin`.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) fn pin_page_slot(&mut self, cx: &mut Context<Self>) {
        for old in self.pages.budget.pin() { self.park_page(&old, cx); }
    }

    /// Abre a página em tela cheia. Viva: motor próprio, que toma uma vaga do orçamento até o diálogo fechar.
    fn open_page_fullscreen(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(api), Some(key)) = (self.session_api(), self.selected_key()) else { return };
        let Some(view) = self.pages.views.get(id) else { return };
        if !expandable(view.state, view.live, view.page.url.is_some(), view.no_image) { return; }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let start = view.page.url.as_deref().map(|url| view.running.as_ref().and_then(|r| r.at.clone()).unwrap_or_else(|| view.local_url(url)));
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let start = None;
        let source = page_fullscreen::Source { page: view.page.clone(), html: view.html.clone(), live: view.live, start, plain: false,
            home: super::presentation::Home::Session, reply_to: None };
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if source.live { self.pin_page_slot(cx); }
        let host = page_fullscreen::Host { hangar: cx.entity().downgrade(), api, name: key.name.clone(), runtime: self.runtime.clone(),
            window: self.pages.window };
        page_fullscreen::open(host, source, window, cx);
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn page_dialog_open(&self, id: &str) -> bool {
        self.pages.views.get(id).and_then(|v| v.running.as_ref()).is_some_and(|r| r.dialog.is_some())
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn page_engine(&self, id: &str) -> Option<Rc<Engine>> {
        self.pages.views.get(id)?.running.as_ref().map(|r| r.engine.clone())
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    /// Os modificadores vão junto: Ctrl/Cmd+clique num link da página vai ao navegador do sistema, como no chat.
    fn page_pointer(&mut self, id: &str, kind: Pointer, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        let Some(view) = self.pages.views.get_mut(id) else { return };
        forward_pointer(view.running.as_ref(), &mut view.pressed, kind, at - view.origin.get(), clicks, modifiers);
    }

    /// `row` é a linha da conversa que desenha o cartão; a pendente (evento `page`) passa a vista à do transcript.
    pub(super) fn render_page_card(&mut self, row: String, page: PageRef, cx: &mut Context<Self>) -> AnyElement {
        if let Some(deck) = page.presentation.clone() { return self.render_presentation(page, &deck, cx); }
        let id = page.id.clone();
        let live = self.pages.live;
        self.pages.views.entry(id.clone()).or_insert_with(|| PageView {
            page: page.clone(), row: String::new(), state: ViewState::Loading, live, busy: false, html: None, reported: None,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            running: None,
            parked: false, last_frame: None, last_slice: (0., 0.), shot: None, no_image: false, focus: cx.focus_handle(), gesture: None, origin: Rc::default(), seen: Rc::default(), inside: Cell::default(), pressed: false, collapsed: false,
            tunnel: None, error: None,
        }).row = row;
        if let Some(view) = self.pages.views.get(&id).filter(|v| v.collapsed) {
            let title = div().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(view.page.title.clone());
            let address = view.page.url.clone().map(|url| div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(url));
            return h_flex().w_full().gap_2()
                .child(h_flex().flex_1().min_w_0().gap_2().child(title).children(address))
                .child(toggle_button(&id, true, cx))
                .into_any_element();
        }
        // Estacionada que saiu da tela e voltou recarrega.
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if self.pages.views.get(&id).is_some_and(|v| v.parked) && self.pages.paint.away.borrow_mut().remove(&id) {
            if let Some(view) = self.pages.views.get_mut(&id) { view.parked = false; }
        }
        self.drive_page(&id, cx);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if self.pages.views.get(&id).is_some_and(|v| v.running.is_some()) { self.pages.budget.touch(&id); }
        let width = self.pages.width.get();
        let column_height = self.panes.column_height.get();
        let scale = self.display_scale;
        let Some(view) = self.pages.views.get_mut(&id) else { return div().into_any_element() };
        let cap = card_height_cap(view.live, view.page.url.is_some(), column_height);
        let bleed = bleed(&view.page);
        let full = expandable(view.state, view.live, view.page.url.is_some(), view.no_image);
        let title = view.page.title.clone();
        let height = px(frame_height_capped(&view.page, width, view.reported, cap));
        let note = |text: String| div().py(px(12.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text);
        match view.state {
            ViewState::Expired => return note(tr_shared("page_expired", &[])).into_any_element(),
            ViewState::Error => {
                let retry = id.clone();
                let reason = view.error.clone().map(|reason| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(reason));
                return v_flex().id(SharedString::from(format!("page-error-{id}"))).role(Role::Alert)
                    .child(h_flex().gap_2()
                        .child(note(tr_shared("page_error", &[("title", &title)])))
                        .child(Button::new(SharedString::from(format!("page-retry-{id}"))).ghost().xsmall().label(tr_shared("page_retry", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| this.retry_page(&retry, cx)))))
                    .children(reason)
                    .into_any_element();
            }
            _ => {}
        }
        let loading = || div().id(SharedString::from(format!("page-loading-{id}"))).size_full().flex().items_center().role(Role::Status).child(note(tr_shared("page_loading", &[("title", &title)])));
        if !view.live && let Some(url) = view.page.url.clone() {
            return v_flex().w_full().gap_1()
                .child(div().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .child(h_flex().gap_2()
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::muted()).child(url.clone()))
                    .child(Button::new(SharedString::from(format!("page-open-{id}"))).ghost().xsmall().icon(IconName::ExternalLink)
                        .label(tr_shared("page_open_browser", &[]))
                        .on_click({ let id = id.clone(); cx.listener(move |this, _, _, cx| this.open_site_outside(&id, url.clone(), cx)) }))
                    .child(toggle_button(&id, false, cx)))
                .into_any_element();
        }
        if !view.live {
            let open = id.clone();
            let image = view.shot.as_ref().map(|(_, _, image)| image.clone());
            let width_cell = self.pages.width.clone();
            // A imagem e a altura estimada vêm da largura real da coluna, não só da página viva.
            let measure = canvas(|_, _, _| {}, move |bounds, _, window, _| record_width(&width_cell, bounds, bleed, window)).absolute().inset_0();
            let outside = tr_shared("page_open_browser", &[]);
            let buttons = h_flex()
                .child(Button::new(SharedString::from(format!("page-open-{id}"))).ghost().xsmall().icon(IconName::ExternalLink)
                    .tooltip(outside.clone()).accessibility_label(outside)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page_in_browser(open.clone(), cx))))
                .children(full.then(|| fullscreen_button(&id, cx)));
            let picture = match (view.state, image, view.no_image) {
                (_, _, true) => note(tr_shared("page_no_image", &[])),
                (_, Some(image), _) => div().w_full().h(height).child(img(image).size_full().object_fit(ObjectFit::Contain)),
                _ => div().w_full().h(height).child(loading()),
            };
            // Medida dentro do fundo liso, como a da página viva: as duas gravam a mesma largura.
            return page_frame(&id, None, buttons, backed(div().relative().w_full().child(measure).child(picture)), bleed, cx);
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let follows = !view.page.own_theme && view.page.url.is_none();
            if let Some(running) = view.running.as_mut().filter(|_| follows) { running.push_theme(card_background(false)); }
            let engine = view.running.as_ref().map(|r| r.engine.clone());
            let framed = view.running.as_ref().is_some_and(|r| r.framed);
            // O site tem altura fixa e rola por dentro: a roda é sempre dele.
            // A página limitada pelo agente ou maior que o teto também, num cartão de um trecho só: mais alto que ele, o
            // resto da página ficaria fora de alcance.
            // A coluna, e não a `list_state`: a lista está emprestada enquanto desenha as linhas, e lê-la aqui fecha o app.
            let slice = slice_height(scale, column_height);
            let inside = view.page.url.is_some() || scrolls_inside(&view.page, width, view.reported, cap);
            view.inside.set(inside);
            let height = if inside && view.page.url.is_none() { height.min(px(slice)) } else { height };
            // Mostra o endereço de lá; o painel do Linux tem o SOCKS da sessão e abre o de lá, o do Windows abre o repasse.
            let site = view.page.url.clone().map(|start| view.running.as_ref().and_then(|r| r.at.as_deref()).map_or(start, |at| view.remote_url(at)));
            let panel = site.as_deref().map(|at| if cfg!(target_os = "linux") { at.to_owned() } else { view.local_url(at) });
            let (paint, origin, width_cell, mark) = (self.pages.paint.clone(), view.origin.clone(), self.pages.width.clone(), id.clone());
            let shown = if self.window_tray.hidden { None } else { engine.clone() };
            let latch = self.pages.wheel_latch.clone();
            let (seen, floating) = (view.seen.clone(), !framed || view.running.as_ref().is_some_and(|r| r.dialog.is_some()));
            let surface = canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |bounds, hitbox, window, _| {
                origin.set(bounds.origin);
                record_width(&width_cell, bounds, bleed, window);
                paint.mark(&mark, shown.as_ref());
                let visible = crate::browser::visible_part(bounds, window);
                if seen.replace(visible) != visible && floating { window.on_next_frame(|window, _| window.refresh()); }
                let Some(engine) = shown else { return };
                if inside { engine.place(bounds, window) } else { engine.place_card(bounds, slice, window) }
                // Roda na fase de captura: antes da lista, que senão rolaria a conversa por cima da página.
                if inside {
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) { return; }
                        // Quem vem rolando a conversa passa por cima da página sem ficar preso nela.
                        if wheel_latched(latch.get(), std::time::Instant::now()) { return; }
                        let delta = event.delta.pixel_delta(px(16.));
                        engine.wheel(event.position - bounds.origin, point(-delta.x, -delta.y));
                        cx.stop_propagation();
                    });
                }
            }).absolute().inset_0();
            let in_sight = |el: AnyElement| {
                let (top, tall) = sight(view.seen.get(), f32::from(height));
                div().absolute().left_0().top(px(top)).w_full().h(px(tall)).child(el).into_any_element()
            };
            let cover = (!framed).then(|| match view.last_frame.clone() {
                // Tirado no tamanho em que saiu da tela: o cartão pode ter mudado desde então, e esticado ele deformava.
                Some(frame) => {
                    let (top, slice) = view.last_slice;
                    div().absolute().left_0().top(px(top)).w_full().h(px(slice.min(f32::from(height))))
                        .child(img(frame).size_full().object_fit(ObjectFit::Contain)).into_any_element()
                }
                None => in_sight(loading().into_any_element()),
            });
            let focused = view.focus.clone();
            let (down, up, up_out, moved, key_down, key_up) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
            let dialog = view.running.as_ref().and_then(|r| r.dialog.as_ref()).map(|d| {
                let target = id.clone();
                in_sight(dialog_box(&id, d, cx.listener(move |this, accept: &bool, _, cx| this.answer_page_dialog(&target, *accept, cx))))
            });
            // A borda sai da altura: sem somá-la, a página mede 2 px a menos, informa isso e o cartão encolhe a cada volta.
            let card = div().id(SharedString::from(format!("page-{id}"))).relative().w_full().h(height + px(2.)).overflow_hidden()
                .rounded(px(8.)).border_1().border_color(transparent_black())
                .track_focus(&view.focus).key_context("BrowserPage").aria_label(title.clone())
                // Só pelo teclado: com o clique, a moldura separava a página da resposta.
                .focus_visible(|el| el.border_color(theme::accent_focus()))
                .child(surface)
                .children(cover)
                .children(dialog)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    focused.focus(window, cx);
                    let Some(view) = this.pages.views.get_mut(&down) else { return };
                    view.gesture = Some(Instant::now());
                    if view.parked { view.parked = false; cx.notify(); }
                    this.page_pointer(&down, Pointer::Down, event.position, event.click_count, &event.modifiers);
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(move |this, event: &MouseUpEvent, _, _| this.page_pointer(&up, Pointer::Up, event.position, 0, &event.modifiers)))
                .on_mouse_up_out(MouseButton::Left, cx.listener(move |this, event: &MouseUpEvent, _, _| this.page_pointer(&up_out, Pointer::Up, event.position, 0, &event.modifiers)))
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, _| this.page_pointer(&moved, Pointer::Move, event.position, 0, &event.modifiers)))
                // A tecla é da página; Esc devolve o foco à conversa. Com o diálogo aberto ela é do campo dele.
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if this.page_dialog_open(&key_down) { return; }
                    cx.stop_propagation();
                    let k = &event.keystroke;
                    if k.key == "escape" { this.root_focus.focus(window, cx); return; }
                    if let Some(view) = this.pages.views.get_mut(&key_down) { view.gesture = Some(Instant::now()); }
                    if let Some(engine) = this.page_engine(&key_down) { forward_key(&engine, k, cx); }
                }))
                .on_key_up(cx.listener(move |this, event: &KeyUpEvent, _, cx| {
                    if this.page_dialog_open(&key_up) { return; }
                    cx.stop_propagation();
                    if let Some(engine) = this.page_engine(&key_up) { engine.key(false, &event.keystroke); }
                }));
            // Do site vai o endereço; da página, o caminho que o servidor desta máquina completa com o bilhete dela.
            let own = site.is_none() && self.session_api().is_some_and(|api| api.is_loopback());
            let to_panel = (panel.is_some() || own).then(|| {
                let target = id.clone();
                Button::new(SharedString::from(format!("page-panel-{id}"))).ghost().xsmall().icon(IconName::PanelRight).label(tr("page_open_panel"))
                    .on_click(cx.listener(move |this, _, window, cx| match panel.clone() {
                        Some(at) => this.open_port_page(at, window, cx),
                        None => this.open_page_panel(&target, cx),
                    }))
            });
            let buttons = h_flex().gap_1().children(to_panel).children(full.then(|| fullscreen_button(&id, cx)));
            return page_frame(&id, site, buttons, backed(card), bleed, cx);
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        div().w_full().h(height).child(loading()).into_any_element()
    }
}

/// Onde o aviso e o diálogo ficam num cartão que pode ser bem mais alto que a janela: na parte à vista, com espaço
/// para a caixa. Antes da primeira pintura, o cartão inteiro.
fn sight((from, to): (f32, f32), height: f32) -> (f32, f32) {
    if to <= from { return (0., height); }
    let tall = (to - from).max(220.).min(height);
    (from.min(height - tall), tall)
}

/// Sobre imagem ou desktop a página transparente perde a letra na textura: fundo liso com margem. Vale para todo
/// cartão porque a largura medida (`pages.width`) é uma só.
fn backed(page: impl IntoElement) -> Div {
    let on = crate::appearance::get().busy_background();
    div().w_full().when(on, |el| el.p(px(12.)).rounded(px(10.)).bg(theme::page_backdrop())).child(page)
}

const PAGE_GROUP: &str = "page-card";

/// Quanto o cartão passa da coluna de cada lado. Com cor própria a página não tem texto a alinhar, e sobre imagem o
/// fundo liso já tem margem.
fn bleed(page: &PageRef) -> f32 {
    if page.own_theme || page.url.is_some() || crate::appearance::get().busy_background() { 0. } else { BLEED }
}

/// A página e, no fim dela, os botões, que só aparecem com o ponteiro ou o foco: sobre a página tapariam o conteúdo. O
/// site mostra ali o endereço. Recolher fica no clique direito.
fn page_frame(id: &str, address: Option<String>, buttons: Div, page: Div, bleed: f32, cx: &mut Context<Hangar>) -> AnyElement {
    let (hangar, target) = (cx.entity().downgrade(), id.to_owned());
    v_flex().id(SharedString::from(format!("page-frame-{id}"))).w_full().group(PAGE_GROUP)
        .child(div().mx(px(-bleed)).child(page))
        .child(h_flex().w_full().gap_2()
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).children(address))
            .child(PageTools { id: SharedString::from(format!("page-tools-{id}")), buttons }))
        .context_menu(move |menu, _, _| {
            let (hangar, target) = (hangar.clone(), target.clone());
            super::sidebar::menu_style(menu).item(PopupMenuItem::new(tr("page_collapse")).icon(IconName::ChevronDown).on_click(move |_, _, cx| {
                let _ = hangar.update(cx, |this, cx| this.toggle_page(&target, cx));
            }))
        })
        .into_any_element()
}

/// Aparecem com o ponteiro na página ou o foco do teclado num deles.
#[derive(IntoElement)]
struct PageTools { id: SharedString, buttons: Div }

impl RenderOnce for PageTools {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window.use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let focused = focus.contains_focused(window, cx);
        h_flex().id(self.id).track_focus(&focus).flex_none().opacity(if focused { 1. } else { 0. })
            .group_hover(PAGE_GROUP, |s| s.opacity(1.)).child(self.buttons)
    }
}

fn fullscreen_button(id: &str, cx: &mut Context<Hangar>) -> Button {
    let tip = tr_shared("page_fullscreen", &[]);
    let target = id.to_owned();
    Button::new(SharedString::from(format!("page-full-{id}"))).ghost().xsmall().icon(IconName::Maximize)
        .tooltip(tip.clone()).accessibility_label(tip)
        .on_click(cx.listener(move |this, _, window, cx| this.open_page_fullscreen(&target, window, cx)))
}

fn toggle_button(id: &str, collapsed: bool, cx: &mut Context<Hangar>) -> Button {
    let tip = tr(if collapsed { "page_expand" } else { "page_collapse" });
    let target = id.to_owned();
    Button::new(SharedString::from(format!("page-toggle-{id}"))).ghost().xsmall()
        .icon(if collapsed { IconName::ChevronRight } else { IconName::ChevronDown })
        .tooltip(tip.clone()).accessibility_label(tip)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_page(&target, cx)))
}

#[cfg(test)]
mod tests {
    // Sem `super::*`: o glob da gpui_kit traz um `test` próprio que sombreia o `#[test]` da std.
    use super::{Budget, FRAME_MAX, HostMsg, Miss, PageRef, ViewState, card_height_cap, exceptions_line, expandable, frame_height, frame_height_capped, miss, page_failure, page_from_event, page_from_result,
        parse_host, retried, scrolls_inside, slice_height, wheel_latched};

    #[test]
    fn a_refused_page_published_in_the_same_turn_is_not_a_failure() {
        use crate::api::dto::ChatEvent;
        let ev = |kind: &str, id: &str, name: Option<&str>, result: Option<&str>| ChatEvent {
            tool_input: Some(serde_json::Map::from_iter([("title".to_owned(), "Custos".into())])), kind: kind.into(), tool_use_id: Some(id.into()), tool_name: name.map(Into::into), result: result.map(Into::into), ..Default::default()
        };
        let page = r#"{"hangar_page":{"id":"p2","title":"T","height":null,"heights":{}}}"#;
        let call = || ev("tool_use", "b", Some("mcp__hangar__html_render"), None);
        // O resultado do Claude vem sem o nome da ferramenta.
        let fixed = [ev("tool_result", "a", None, Some("erro_pagina_invalida")), call(), ev("tool_result", "b", None, Some(page))];
        assert!(retried("Custos", &fixed));
        assert!(!retried("Prazos", &fixed), "outra página");
        assert!(!retried("Custos", &fixed[..2]), "ainda sem resposta");
        assert!(!retried("Custos", &[call(), ev("tool_result", "b", None, Some("erro_pagina_invalida"))]));
        assert!(!retried("Custos", &[ev("user_msg", "u", None, None), call(), ev("tool_result", "b", None, Some(page))]), "outro turno");
        assert!(!retried("Custos", &[ev("tool_use", "b", Some("Bash"), None), ev("tool_result", "b", None, Some(page))]), "outra ferramenta");
    }

    #[test]
    fn a_section_link_and_a_dialog_stay_in_sight() {
        use super::{reveal_step, sight};
        let area = (100., 900.);
        assert_eq!(reveal_step((11_100., 11_140.), area, true), 10_984., "a seção vai ao começo da conversa");
        assert_eq!(reveal_step((300., 340.), area, false), 0., "o campo à vista não rola nada");
        assert_eq!(reveal_step((40., 80.), area, false), -76.);
        assert_eq!(reveal_step((890., 930.), area, false), 46.);
        assert_eq!(sight((9000., 9900.), 18_000.), (9000., 900.));
        assert_eq!(sight((17_950., 18_000.), 18_000.), (17_780., 220.), "sobra pouco à vista: a caixa ainda cabe");
        assert_eq!(sight((0., 0.), 500.), (0., 500.));
        let reveal = r#"{"method":"ui/reveal","params":{"top":5,"bottom":9,"start":true,"scroll":3}}"#;
        assert_eq!(parse_host(reveal), Some(HostMsg::Reveal { top: 5., bottom: 9., start: true, scroll: 3. }));
        assert_eq!(parse_host(r#"{"method":"ui/reveal","params":{"top":-1,"bottom":9,"scroll":0}}"#), None);
    }

    #[test]
    fn a_wheel_gesture_started_on_the_conversation_stays_with_it() {
        let now = std::time::Instant::now();
        let ago = |ms| now.checked_sub(std::time::Duration::from_millis(ms));
        assert!(wheel_latched(ago(100), now), "mesmo gesto: a página não pega a roda");
        assert!(!wheel_latched(ago(500), now), "giro novo com o cursor na página é dela");
        assert!(!wheel_latched(None, now));
    }

    #[test]
    fn page_event_keeps_only_web_addresses() {
        let event = |url: &str| serde_json::json!({"tool": "mcp__hangar__html_render", "ts": 12.5,
            "hangar_page": {"id": "p1", "title": "T", "url": url}});
        let (page, ts) = page_from_event(event("https://x.dev")).unwrap();
        assert_eq!((page.id.as_str(), page.url.as_deref(), ts), ("p1", Some("https://x.dev"), 12.5));
        assert_eq!(page_from_event(event("javascript:alert(1)")).unwrap().0.url, None);
        assert!(page_from_event(serde_json::json!({"hangar_page": {"id": "p1", "title": "T"}})).is_none(), "sem hora não vale");
    }

    #[test]
    fn answered_call_without_page_is_a_visible_failure() {
        let name = "mcp__hangar__html_render";
        assert_eq!(page_failure(name, "erro_paginas_indisponivel: OSError").as_deref(), Some("erro_paginas_indisponivel: OSError"));
        assert_eq!(page_failure(name, &"x".repeat(400)).unwrap().chars().count(), 301, "cortado com reticências");
        assert!(page_failure(name, r#"{"hangar_page":{"id":"a","title":"T"}}"#).is_none());
        assert!(page_failure(name, r#"{"draft":{"id":"b"}}"#).is_none(), "rascunho segue como chamada comum");
        let with_shot = serde_json::json!([{"type": "image"}, {"type": "text", "text": "[Image: source: /x/shot.png]"},
            {"type": "text", "text": r#"{"draft":{"id":"b"}}"#}]).to_string();
        assert!(page_failure(name, &with_shot).is_none(), "rascunho com print também não é falha");
        let agy_draft = "{\"draft\":{\"id\":\"c\"}}\n[Resource offloaded to file:///tmp/media_0.png]";
        assert!(page_failure(name, agy_draft).is_none(), "rascunho do Antigravity com sufixo de anexo não é falha");
        let prefixed_draft = "404 note\n{\"draft\":{\"id\":\"d\"}}";
        assert!(page_failure(name, prefixed_draft).is_none(), "prefixo escalar não bloqueia o fallback");
        let multiline_prefixed = "404 note\n{\n  \"draft\": {\n    \"id\": \"e\"\n  }\n}\n[Resource offloaded to file:///tmp/x.png]";
        assert!(page_failure(name, multiline_prefixed).is_none(), "objeto multilinha após prefixo é reconhecido");
        let prefixed_array = "note\n[{\"type\":\"text\",\"text\":\"{\\\"draft\\\":{\\\"id\\\":\\\"f\\\"}}\"}]";
        assert!(page_failure(name, prefixed_array).is_none(), "array MCP após prefixo é reconhecido");
        let bracketed_prefix = "[404] note\n{\"draft\":{\"id\":\"g\"}}";
        assert!(page_failure(name, bracketed_prefix).is_none(), "prefixo entre colchetes não impede reconhecer o JSON seguinte");
        let many_images = format!("{}{{\"draft\":{{\"id\":\"h\"}}}}", "[Image: source: /tmp/shot.png]\n".repeat(20));
        assert!(page_failure(name, &many_images).is_none(), "mais de 16 linhas [Image: ...] não ocultam o rascunho");
        assert!(page_failure("Read", "erro").is_none());
    }

    #[test]
    fn reads_only_hangar_page() {
        let ok = r#"{"hangar_page":{"id":"a","title":"T","height":null,"heights":{"728":300}},"message":"x"}"#;
        assert_eq!(page_from_result("mcp__hangar__html_render", ok).unwrap().id, "a");
        assert!(!page_from_result("mcp__hangar__html_render", ok).unwrap().own_theme, "página antiga segue o tema");
        let own = r#"{"hangar_page":{"id":"a","title":"T","own_theme":true}}"#;
        assert!(page_from_result("mcp__hangar__html_render", own).unwrap().own_theme);
        assert!(page_from_result("mcp__hangar__html_render", r#"{"draft":{"id":"b"}}"#).is_none());
        assert!(page_from_result("Read", ok).is_none());
    }

    #[test]
    fn reads_mcp_content_blocks() {
        let blocks = serde_json::json!([{"type": "text", "text": r#"{"hangar_page":{"id":"a","#}, {"type": "text", "text": r#""title":"T"}}"#}]).to_string();
        assert_eq!(page_from_result("mcp__hangar__html_render", &blocks).unwrap().title, "T");
    }

    #[test]
    fn reads_codex_call_tool_result() {
        let both = serde_json::json!({"content": [{"type": "text", "text": "outro"}],
            "structuredContent": {"hangar_page": {"id": "s", "title": "T"}}}).to_string();
        assert_eq!(page_from_result("mcp__hangar__html_render", &both).unwrap().id, "s");
        let text = serde_json::json!({"content": [{"type": "text", "text": r#"{"hangar_page":{"id":"a","#}, {"type": "text", "text": r#""title":"T"}}"#}]}).to_string();
        assert_eq!(page_from_result("hangar.html_render", &text).unwrap().id, "a");
        let err = serde_json::json!({"content": [{"type": "text", "text": "erro"}], "isError": true}).to_string();
        assert!(page_from_result("mcp__hangar__html_render", &err).is_none());
    }

    #[test]
    fn budget_evicts_oldest() {
        let mut b = Budget::default();
        for id in ["a", "b", "c", "d"] { assert_eq!(b.touch(id), None); }
        assert_eq!(b.touch("a"), None);
        assert_eq!(b.touch("e"), Some("b".into()));
    }

    #[test]
    fn pinned_fullscreen_takes_a_slot_until_released() {
        let mut b = Budget::default();
        for id in ["a", "b", "c", "d"] { assert_eq!(b.touch(id), None); }
        assert_eq!(b.pin(), vec!["a".to_owned()]);
        assert_eq!(b.touch("b"), None, "quem já está vivo não expulsa ninguém");
        assert_eq!(b.touch("e"), Some("c".into()));
        b.unpin();
        b.unpin();
        assert_eq!(b.touch("f"), None, "a vaga voltou, e soltar de novo não fica negativo");
    }

    #[test]
    fn clear_keeps_the_pinned_slot() {
        let mut b = Budget::default();
        assert!(b.pin().is_empty());
        b.clear();
        for id in ["a", "b", "c"] { assert_eq!(b.touch(id), None); }
        assert_eq!(b.touch("d"), Some("a".into()), "conversa recarregada com a tela cheia aberta: a vaga dela continua");
    }

    #[test]
    fn fullscreen_only_for_a_page_on_screen() {
        assert!(expandable(ViewState::Ready, true, false, false));
        assert!(expandable(ViewState::Ready, true, true, false), "site vivo abre no diálogo");
        assert!(expandable(ViewState::Ready, false, false, false), "imagem estática amplia");
        assert!(!expandable(ViewState::Ready, false, true, false), "site sem página viva fica com o navegador");
        assert!(!expandable(ViewState::Ready, false, false, true), "sem imagem não há o que ampliar");
        for state in [ViewState::Loading, ViewState::Error, ViewState::Expired] { assert!(!expandable(state, true, false, false)); }
    }

    #[test]
    fn page_failures_by_server_code() {
        assert_eq!(miss(Some(404), Some("erro_pagina_sem_imagem")), Miss::NoImage);
        assert_eq!(miss(Some(404), Some("erro_pagina_expirou")), Miss::Expired);
        assert_eq!(miss(Some(404), None), Miss::Other);
        assert_eq!(miss(None, Some("erro_pagina_expirou")), Miss::Other);
    }

    #[test]
    fn height_rules() {
        let p = PageRef { id: "a".into(), title: "T".into(), height: Some(300), heights: [(728, 380)].into(), own_theme: false, url: None, presentation: None };
        assert_eq!(frame_height(&p, 700., None), 300.);
        assert!(scrolls_inside(&p, 700., None, 2000.));
        let free = PageRef { height: None, ..p.clone() };
        assert_eq!(frame_height(&free, 700., Some(18000.)), 18000., "o cartão tem a altura da página");
        assert_eq!(frame_height(&free, 700., Some(50000.)), 20000.);
        assert!(scrolls_inside(&free, 700., Some(5000.), 2000.));
        assert!(!scrolls_inside(&free, 700., None, 2000.));
        // A página cresce com o conteúdo, qualquer que seja a janela; só o site segue a coluna.
        let cap = card_height_cap(true, false, 800.);
        assert_eq!(frame_height_capped(&free, 700., Some(1600.), cap), 1600.);
        assert!(!scrolls_inside(&free, 700., Some(1600.), cap));
        assert_eq!(card_height_cap(true, true, 800.), 608.);
        assert_eq!(card_height_cap(false, false, 800.), 4000.);
        // Quadro maior que a textura da placa não existe: tela de escala alta encurta o trecho.
        assert!(slice_height(3., 900.) * crate::browser::frame_scale(3.) <= FRAME_MAX);
        assert_eq!(slice_height(1., 900.), 4000.);
        assert_eq!(slice_height(1., 4600.), 4600., "janela mais alta que o trecho: ele a cobre inteira");
        assert!(slice_height(3., 9000.) * crate::browser::frame_scale(3.) <= 16384.);
        let site = PageRef { url: Some("http://localhost:3000/cidades".into()), height: None, ..p.clone() };
        assert_eq!(frame_height(&site, 700., Some(100.)), 640., "site tem moldura fixa");
        assert_eq!(frame_height(&PageRef { height: Some(900), ..site }, 700., None), 900.);
    }

    #[test]
    fn site_page_keeps_only_web_url() {
        let read = |url: &str| page_from_result("mcp__hangar__html_render",
            &serde_json::json!({"hangar_page": {"id": "a", "title": "T", "height": 640, "url": url}}).to_string()).unwrap().url;
        assert_eq!(read("http://localhost:3000/cidades").as_deref(), Some("http://localhost:3000/cidades"));
        assert_eq!(read("javascript:alert(1)"), None);
    }

    #[test]
    fn host_messages_are_filtered() {
        let size = |h: &str| format!(r#"{{"jsonrpc":"2.0","method":"ui/notifications/size-changed","params":{{"height":{h}}}}}"#);
        assert_eq!(parse_host(&size("320")), Some(HostMsg::Height(320.)));
        assert_eq!(parse_host(&size("-1")), None);
        assert_eq!(parse_host(&size("\"x\"")), None);
        let link = |u: &str| format!(r#"{{"method":"ui/open-link","params":{{"url":"{u}"}}}}"#);
        assert_eq!(parse_host(&link("https://a.dev/x")), Some(HostMsg::Link("https://a.dev/x".into(), false)));
        // Ctrl ou Cmd no clique: o link vai ao navegador do sistema, como no chat.
        let with = |m: &str| format!(r#"{{"method":"ui/open-link","params":{{"url":"https://a.dev/x","{m}":true}}}}"#);
        assert_eq!(parse_host(&with("ctrlKey")), Some(HostMsg::Link("https://a.dev/x".into(), true)));
        assert_eq!(parse_host(&with("metaKey")), Some(HostMsg::Link("https://a.dev/x".into(), true)));
        assert_eq!(parse_host(&link("javascript:alert(1)")), None);
        assert_eq!(parse_host(&link("file:///etc/passwd")), None);
        assert_eq!(parse_host(r#"{"method":"ui/other"}"#), None);
        assert_eq!(parse_host("not json"), None);
        // Copiar que a página não conseguiu: o app grava o texto, e só texto.
        let copy = |t: &str| format!(r#"{{"jsonrpc":"2.0","method":"ui/copy","params":{{"text":{t}}}}}"#);
        assert_eq!(parse_host(&copy(r#""a\nb""#)), Some(HostMsg::Copy("a\nb".into())));
        assert_eq!(parse_host(&copy("42")), None);
        assert_eq!(parse_host(r#"{"method":"ui/copy"}"#), None);
    }

    #[test]
    fn page_exceptions_reach_the_diary_as_code_and_count_only() {
        let line = exceptions_line(3);
        assert_eq!((line["evento"].as_str(), line["codigo"].as_str(), line["quantidade"].as_u64()), (Some("page.exceptions"), Some("page_exception"), Some(3)));
        let keys: Vec<&str> = line.as_object().unwrap().keys().map(String::as_str).collect();
        assert!(keys.iter().all(|k| ["evento", "nivel", "codigo", "quantidade"].contains(k)), "nada da página: {keys:?}");
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn sheet_contrast_tracks_solidity_without_painting_the_card() {
        use crate::appearance::{Appearance, Reading, ThemeMode, with_test_appearance};
        let mut look = Appearance::default();
        look.theme = ThemeMode::Dark;
        look.reading = Reading::Sheet;
        for solidity in [0, 100] {
            look.sheet_solidity = solidity;
            with_test_appearance(look, || {
                let key = super::theme_key(super::card_background(false));
                assert!(key.bg.is_none());
                let surface = if solidity == 100 { crate::theme::sheet() } else { crate::theme::background() };
                assert_eq!(key.surface, super::hsla_rgb(surface));
            });
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn page_font_is_a_valid_css_string_and_mono_falls_back_to_the_embedded() {
        use super::{embedded_faces, font_stack};
        assert_eq!(font_stack("Inter"), r#""Inter", system-ui, sans-serif"#);
        assert_eq!(font_stack(r#"Odd "Q" \ Sans"#), r#""Odd \"Q\" \\ Sans", system-ui, sans-serif"#);
        assert_eq!(font_stack("JetBrainsMono Nerd Font"), r#""JetBrainsMono Nerd Font", "JetBrains Mono", system-ui, sans-serif"#);
        assert!(embedded_faces("JetBrainsMono Nerd Font").is_some());
        assert!(embedded_faces("Some Installed Font").is_none());
    }
}
