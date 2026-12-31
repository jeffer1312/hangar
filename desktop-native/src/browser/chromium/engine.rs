//! Navegador do painel no Linux: um alvo do Chromium sem janela por sessão. A página chega como screencast, cada
//! quadro gravado numa textura do device da GPUI, e a entrada do painel vira `Input.*`.
use std::{
    cell::{Cell, RefCell},
    collections::{HashSet, VecDeque},
    future::Future,
    pin::pin,
    rc::Rc,
    sync::{
        Arc, Condvar, LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use base64::Engine as _;
use futures::future::{Either, select};
use gpui_kit::*;
use gpui_renderer_wgpu::wgpu;
use serde_json::{Value, json};

use super::{
    launch,
    pipe::{Acker, Browser, CLOSED, Kind, Session},
};
use crate::browser::{DownloadSink, Event, NewTab, Pointer, keys::{key_event, modifier_bits}, model};

/// Último quadro do screencast, já na GPU, com o tamanho em px CSS da página que ele mostra.
struct Shown {
    texture: wgpu::Texture,
    device: wgpu::Device,
    page: Option<(f32, f32)>,
    /// Quanto a página estava rolada neste quadro.
    top: f32,
}

/// Tamanho em px CSS da página que um quadro mostra, pelo `metadata` dele (`deviceWidth` × `deviceHeight`). Os pixels
/// do quadro não dizem: a densidade deles é a do processo do Chromium, não a emulada.
fn page_size(metadata: &Value) -> Option<(f32, f32)> {
    let side = |key: &str| metadata[key].as_f64().filter(|v| v.is_finite() && *v > 0.).map(|v| v as f32);
    Some((side("deviceWidth")?, side("deviceHeight")?))
}

/// O que um quadro mostra: o tamanho da página e quanto ela estava rolada.
type Seen = (Option<(f32, f32)>, f32);

/// Um quadro chegado: base64, número para a confirmação e o que ele mostra.
type Arrived = (String, Value, Seen);

/// Marca o quadro que veio como textura da placa, e não como imagem em base64.
const SHARED: &str = "shared:";

fn is_shared(data: &str) -> bool { data.starts_with(SHARED) }

/// Limite de threads de decodificação divididas entre todos os `Engine`s (abas do painel e páginas da conversa).
const FRAME_WORKERS: usize = 2;

/// Na página de site, endereço de app da máquina (`slack:`, `mailto:`; a lista de `model::external_url`) não navega:
/// deixado ao Chromium, ele abre o "Abrir este app?", modal da aba e invisível sem janela, e a aba para de receber
/// tecla e clique até o navegador fechar. Link, `location`, formulário, `target`, `window.open` e `iframe` viram uma
/// navegação cancelada aqui, que o `Page.frameScheduledNavigation` entrega ao app. Sem `Runtime.enable` nem binding:
/// site que detecta automação veria o Runtime ligado.
const EXTERNAL_SCHEMES_JS: &str = r#"(() => {
    const kept = new RegExp('^(' + __KEPT__ + '):$', 'i');
    const outside = (u) => { try { return !kept.test(new URL(u, location.href).protocol); } catch { return false; } };
    const go = (u) => { const r = navigation.navigate(new URL(u, location.href).href); r.committed.catch(() => {}); r.finished.catch(() => {}); };
    if (!globalThis.navigation) return;
    navigation.addEventListener('navigate', (e) => { if (e.cancelable && outside(e.destination.url)) e.preventDefault(); });
    addEventListener('click', (e) => {
        const a = e.target instanceof Element && e.target.closest('a[href]');
        if (a && a.target && a.target !== '_self' && outside(a.href)) { e.preventDefault(); go(a.href); }
    }, true);
    const src = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, 'src');
    Object.defineProperty(HTMLIFrameElement.prototype, 'src', { ...src, set(v) { if (outside(String(v))) return go(String(v)); src.set.call(this, v); } });
    const setAttribute = Element.prototype.setAttribute;
    HTMLIFrameElement.prototype.setAttribute = function (name, value) {
        if (String(name).toLowerCase() === 'src' && outside(String(value))) return go(String(value));
        return setAttribute.call(this, name, value);
    };
    const open = window.open;
    window.open = function (u, ...rest) { if (u != null && outside(String(u))) { go(String(u)); return null; } return open.call(this, u, ...rest); };
})();"#;

/// Começo do endereço inventado que leva ao app o texto copiado pela página, pelo mesmo caminho do `EXTERNAL_SCHEMES_JS`.
/// O sorteio deixa só o `COPY_JS` mandar: anúncio em `iframe` também navega.
static COPY_PREFIX: LazyLock<String> = LazyLock::new(|| {
    let mut raw = [0u8; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw).expect("sorteio do sistema");
    format!("hangar-copy:{}:", raw.iter().map(|b| format!("{b:02x}")).collect::<String>())
});

/// O Chromium sem janela tem área de transferência própria: o que a página copia não chega à do sistema. O texto sai
/// numa navegação cancelada, escondida dos ouvintes do site. Sem `currentEntry` (página vazia, origem opaca) o
/// `navigate` não dispara e a navegação sairia de verdade. As funções são guardadas antes do site, que poderia trocá-las
/// para ler o prefixo ou fingir um gesto.
const COPY_JS: &str = r#"(() => {
    if (!globalThis.navigation) return;
    const { apply } = Reflect, { navigate } = navigation, { preventDefault, stopImmediatePropagation } = Event.prototype;
    const encode = encodeURIComponent, { toWellFormed } = String.prototype, activation = navigator.userActivation;
    // Fora do `send`: o texto de uma função é legível pela página.
    const prefix = '__COPY__';
    const isActive = Object.getOwnPropertyDescriptor(UserActivation.prototype, 'isActive').get;
    const clicked = () => apply(isActive, activation, []);
    let sending = false;
    for (const type of ['navigate', 'navigateerror']) navigation.addEventListener(type, (e) => {
        if (sending) { apply(preventDefault, e, []); apply(stopImmediatePropagation, e, []); }
    });
    const send = async (text) => {
        if (!text || !clicked() || !navigation.currentEntry) return;
        // Navegar no meio de uma troca de tela do site a cancelaria.
        await navigation.transition?.finished.catch(() => {});
        const url = prefix + encode(apply(toWellFormed, text, []));
        sending = true;
        try { const r = apply(navigate, navigation, [url]); r.committed.catch(() => {}); r.finished.catch(() => {}); } finally { sending = false; }
    };
    const clipboard = globalThis.Clipboard?.prototype;
    if (clipboard) {
        const { writeText, write } = clipboard;
        // Sem janela o Chromium pode negar a permissão que o Chrome dá no clique; o texto sai do mesmo jeito.
        const attempt = async (original, self, args, hasText) => {
            const forgive = hasText && clicked();
            try { await apply(original, self, args); } catch (e) { if (!forgive || e.name !== 'NotAllowedError') throw e; }
        };
        Object.assign(clipboard, {
            async writeText(text) { await attempt(writeText, this, arguments, true); send(text); },
            async write(items) {
                const item = Array.from(items).find((i) => i.types.includes('text/plain'));
                await attempt(write, this, arguments, item);
                if (item) try { send(await (await item.getType('text/plain')).text()); } catch {}
            },
        });
    }
    for (const type of ['copy', 'cut']) addEventListener(type, (e) => {
        const data = e.clipboardData;
        if (!e.isTrusted || !data) return;
        const text = __SELECTED__(e.composedPath()[0]);
        let own;
        const setData = data.setData;
        data.setData = (kind, value) => { if (/^text(\/plain.*)?$/i.test(kind)) own = String(value); return setData.call(data, kind, value); };
        // Depois dos ouvintes do site, que podem trocar o texto: no Ctrl+C uma microtarefa rodaria antes deles.
        setTimeout(() => send(e.defaultPrevented ? own : text));
    }, true);
})();"#;

/// O texto que o `COPY_JS` mandou num endereço.
fn copied_text(url: &str) -> Option<String> {
    crate::composer::percent_decode(url.strip_prefix(COPY_PREFIX.as_str())?).filter(|text| !text.is_empty())
}

/// Os scripts da página de site. O de copiar vem antes, para o outro ouvinte não ver a navegação dele. A lista é a de
/// `model::BROWSER_SCHEMES`: uma só decide o que fica na página e o que vai ao sistema.
static SITE_SCRIPTS: LazyLock<String> =
    LazyLock::new(|| COPY_JS.replace("__COPY__", &COPY_PREFIX).replace("__SELECTED__", model::SELECTED_TEXT) + "\n" + &EXTERNAL_SCHEMES_JS.replace("__KEPT__", &format!("'{}'", model::BROWSER_SCHEMES.join("|"))));

/// Pool compartilhado de decodificação de quadros PNG: mantém poucas threads fixas em vez de uma por aba/cartão.
struct FramePool {
    state: Mutex<PoolState>,
    wake: Condvar,
}

#[derive(Default)]
struct PoolState {
    ready: VecDeque<Arc<Surface>>,
    /// Avança em todo `hide`/`close`: cada worker ocioso encolhe os próprios buffers quando a fila esvazia.
    shrink_epoch: u64,
    #[cfg(test)]
    stop: bool,
    #[cfg(test)]
    shrinks_done: u64,
}

impl FramePool {
    fn shared() -> Arc<Self> {
        static SHARED: OnceLock<Arc<FramePool>> = OnceLock::new();
        SHARED.get_or_init(|| {
            let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(FRAME_WORKERS));
            let (pool, _handles) = Self::spawn(workers);
            pool
        }).clone()
    }

    fn spawn(workers: usize) -> (Arc<Self>, Vec<std::thread::JoinHandle<()>>) {
        let pool = Arc::new(Self { state: Mutex::default(), wake: Condvar::new() });
        let mut handles = Vec::with_capacity(workers.max(1));
        for index in 0..workers.max(1) {
            let worker = pool.clone();
            match std::thread::Builder::new().name(format!("chromium-frames-{index}")).spawn(move || worker.worker_loop()) {
                Ok(handle) => handles.push(handle),
                Err(e) => eprintln!("[nav] sem thread para os quadros: {e}"),
            }
        }
        (pool, handles)
    }

    fn push(&self, surface: Arc<Surface>) {
        lock(&self.state).ready.push_back(surface);
        self.wake.notify_one();
    }

    fn request_shrink(&self) {
        let mut state = lock(&self.state);
        state.shrink_epoch = state.shrink_epoch.wrapping_add(1);
        drop(state);
        self.wake.notify_all();
    }

    #[cfg(test)]
    fn shutdown(&self, handles: Vec<std::thread::JoinHandle<()>>) {
        lock(&self.state).stop = true;
        self.wake.notify_all();
        for handle in handles { let _ = handle.join(); }
    }

    fn worker_loop(&self) {
        // Buffers do worker, reaproveitados entre quadros e superfícies: um quadro do painel tem megabytes.
        let (mut bytes, mut pixels) = (Vec::new(), Vec::new());
        let mut shrunk = 0u64;
        loop {
            let surface = {
                let mut state = lock(&self.state);
                loop {
                    if let Some(surface) = state.ready.pop_front() { break surface; }
                    if state.shrink_epoch != shrunk {
                        bytes.clear();
                        bytes.shrink_to(0);
                        pixels.clear();
                        pixels.shrink_to(0);
                        shrunk = state.shrink_epoch;
                        #[cfg(test)]
                        { state.shrinks_done += 1; }
                    }
                    #[cfg(test)]
                    if state.stop { return; }
                    state = self.wake.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
            };
            surface.decode_one(&mut bytes, &mut pixels);
        }
    }
}

#[cfg(test)]
type TestUpload = Arc<dyn Fn(&str, &mut Vec<u8>, &mut Vec<u8>) -> Result<(), String> + Send + Sync>;

/// Dividido com a thread de leitura do pipe, que só guarda o quadro, e com o pool que o decodifica: nada passa pela interface.
struct Surface {
    shown: Mutex<Option<Shown>>,
    slot: Mutex<Slot>,
    /// A textura foi recriada (primeiro quadro, outro tamanho): um desenho guardado ainda aponta para a antiga.
    replaced: AtomicBool,
    /// Cartão da conversa: a rolagem do quadro diz onde pintá-lo. No painel ela muda a cada quadro e não importa.
    card: AtomicBool,
    events: async_channel::Sender<Event>,
    /// Confirma um quadro ao Chromium. Ele só manda o próximo com poucos sem confirmação, então confirmar depois de
    /// desenhar faz a página produzir quadros no ritmo da tela, e nenhum quando a janela não desenha.
    ack: Acker,
    pool: Arc<FramePool>,
    #[cfg(test)]
    test_upload: Option<TestUpload>,
}

#[derive(Default)]
struct Slot {
    /// Último quadro chegado: o que chega antes de ele ser decodificado o substitui.
    data: Option<Arrived>,
    /// Há um `Event::Frame` que a tela ainda não desenhou: o próximo quadro espera, sem decodificar à toa.
    unseen: bool,
    /// Esta superfície já está na fila do pool ou sendo decodificada agora: impede dois workers no mesmo alvo.
    scheduled: bool,
    /// Avança em `pause`/`hide`/`close`: descarta quadro cuja decodificação já estava em voo antes de pausar/esconder.
    hide_gen: u64,
    /// Avança só em `hide`/`close`: zera a textura `shown` quando a página realmente sai da memória (bandeja/fechamento).
    clear_gen: u64,
    /// Número do quadro decodificado, confirmado quando a tela o desenhar.
    drawn: Option<Value>,
    /// Quadros trocados antes de decodificar, confirmados junto com o próximo desenho: confirmar na hora liberaria o
    /// Chromium a mandar outro, e ele seguiria a todo vapor com a tela parada.
    owed: Vec<Value>,
    closed: bool,
}

impl Slot {
    /// O quadro a decodificar agora: só o mais recente, e só depois de a tela ter desenhado o anterior.
    /// A textura da placa não espera: a página a retoma logo, e o que se copiasse depois já seria outra coisa.
    fn next(&mut self) -> Option<Arrived> { if self.unseen && !self.data.as_ref().is_some_and(|(data, ..)| is_shared(data)) { None } else { self.data.take() } }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(PoisonError::into_inner) }

/// Só para medir: com `HANGAR_NATIVE_NAV_TRACE` no ambiente, uma linha por segundo no stderr com os quadros que
/// chegaram, os decodificados (e o tempo médio deles) e as pinturas da página.
mod trace {
    use std::sync::{OnceLock, atomic::{AtomicU64, Ordering::Relaxed}};
    pub static ARRIVED: AtomicU64 = AtomicU64::new(0);
    pub static DECODED: AtomicU64 = AtomicU64::new(0);
    pub static DECODE_US: AtomicU64 = AtomicU64::new(0);
    pub static PAINTED: AtomicU64 = AtomicU64::new(0);

    pub fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = std::env::var_os("HANGAR_NATIVE_NAV_TRACE").is_some();
            if on {
                let _ = std::thread::Builder::new().name("nav-trace".into()).spawn(|| loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let (a, d, us, p) = (ARRIVED.swap(0, Relaxed), DECODED.swap(0, Relaxed), DECODE_US.swap(0, Relaxed), PAINTED.swap(0, Relaxed));
                    eprintln!("nav chegaram={a} decodificados={d} decod_ms={:.1} pinturas={p}", if d > 0 { us as f64 / d as f64 / 1000. } else { 0. });
                });
            }
            on
        })
    }

    pub fn add(counter: &AtomicU64, n: u64) { if on() { counter.fetch_add(n, Relaxed); } }
}

impl Surface {
    fn new(events: async_channel::Sender<Event>, ack: Acker) -> Arc<Self> {
        Self::in_pool(events, ack, FramePool::shared())
    }

    fn in_pool(events: async_channel::Sender<Event>, ack: Acker, pool: Arc<FramePool>) -> Arc<Self> {
        Arc::new(Surface {
            shown: Mutex::new(None), slot: Mutex::default(), replaced: AtomicBool::new(false), card: AtomicBool::new(false), events, ack, pool,
            #[cfg(test)] test_upload: None,
        })
    }

    /// Na thread de leitura do pipe: guarda no slot único e agenda no pool compartilhado se pronta.
    fn frame(self: &Arc<Self>, mut params: Value) {
        let id = params["sessionId"].take();
        let data = match (params["shared"].take(), params.get_mut("data").map(Value::take)) {
            (shared @ Value::Object(_), _) => format!("{SHARED}{shared}"),
            (_, Some(Value::String(data))) => data,
            _ => return (self.ack)(id),
        };
        trace::add(&trace::ARRIVED, 1);
        let page = (page_size(&params["metadata"]), crate::browser::page_top(&params["metadata"]));
        let push = {
            let mut slot = lock(&self.slot);
            if slot.closed { return; }
            let waits = slot.unseen && !is_shared(&data);
            if let Some((_, old, _)) = slot.data.replace((data, id, page)) { slot.owed.push(old); }
            if !waits && !slot.scheduled {
                slot.scheduled = true;
                true
            } else {
                false
            }
        };
        if push { self.pool.push(Arc::clone(self)); }
    }

    /// Decodifica um único quadro desta superfície numa thread do pool compartilhado.
    fn decode_one(self: &Arc<Self>, bytes: &mut Vec<u8>, pixels: &mut Vec<u8>) {
        let (data, id, page, generation, clear_gen) = {
            let mut slot = lock(&self.slot);
            if slot.closed {
                slot.scheduled = false;
                return;
            }
            let Some((data, id, page)) = slot.next() else {
                slot.scheduled = false;
                return;
            };
            (data, id, page, slot.hide_gen, slot.clear_gen)
        };
        let started = std::time::Instant::now();
        #[cfg(test)]
        let uploaded = match &self.test_upload {
            Some(f) => f(&data, bytes, pixels),
            None => self.upload(&data, page, bytes, pixels),
        };
        #[cfg(not(test))]
        let uploaded = self.upload(&data, page, bytes, pixels);
        match uploaded {
            Ok(()) => {
                let mut copied = None;
                let stale = {
                    let mut slot = lock(&self.slot);
                    if slot.closed || slot.hide_gen != generation {
                        // Mantém `scheduled = true` até finalizar o descarte (se `clear_gen` avançou, solta `shown`).
                        Some((!slot.closed, slot.closed || slot.clear_gen != clear_gen))
                    } else {
                        trace::add(&trace::DECODED, 1);
                        trace::add(&trace::DECODE_US, started.elapsed().as_micros() as u64);
                        slot.scheduled = false;
                        // Copiada a textura, a página já pode desenhar a próxima. Só espera a tela quando ela está atrasada.
                        if !std::mem::replace(&mut slot.unseen, true) && is_shared(&data) { copied = Some(id.clone()); }
                        else if let Some(old) = slot.drawn.replace(id.clone()) { slot.owed.push(old); }
                        None
                    }
                };
                if let Some((should_ack, drop_shown)) = stale {
                    if drop_shown { *lock(&self.shown) = None; }
                    let push = {
                        let mut slot = lock(&self.slot);
                        slot.scheduled = false;
                        if !slot.closed && !slot.unseen && slot.data.is_some() { slot.scheduled = true; true } else { false }
                    };
                    if should_ack { (self.ack)(id); }
                    if push { self.pool.push(Arc::clone(self)); }
                } else {
                    if let Some(id) = copied { (self.ack)(id); }
                    let _ = self.events.try_send(Event::Frame);
                }
            }
            Err(e) => {
                eprintln!("[nav] quadro do Chromium descartado: {e}");
                // Sem a textura não haverá outro quadro: a página fecha com aviso, e a próxima abre no Chromium.
                if is_shared(&data) && super::fluid::give_up(&e) { let _ = self.events.try_send(Event::Closed); }
                let (should_ack, push) = {
                    let mut slot = lock(&self.slot);
                    slot.scheduled = false;
                    let push = if !slot.closed && !slot.unseen && slot.data.is_some() { slot.scheduled = true; true } else { false };
                    (!slot.closed, push)
                };
                if should_ack { (self.ack)(id); }
                if push { self.pool.push(Arc::clone(self)); }
            }
        }
    }

    /// A tela desenhou: confirma o quadro ao Chromium e libera o próximo para decodificar.
    fn seen(self: &Arc<Self>) {
        let (drawn, owed, push) = {
            let mut slot = lock(&self.slot);
            if std::mem::take(&mut slot.unseen) { trace::add(&trace::PAINTED, 1); }
            let drawn = slot.drawn.take();
            let owed = std::mem::take(&mut slot.owed);
            let push = if !slot.closed && !slot.scheduled && slot.data.is_some() { slot.scheduled = true; true } else { false };
            (drawn, owed, push)
        };
        for id in drawn.into_iter().chain(owed) { (self.ack)(id); }
        if push { self.pool.push(Arc::clone(self)); }
    }

    /// Tamanho lógico em px CSS e dimensões em pixels da textura do último quadro exibido.
    fn shown_frame_size(&self) -> Option<((f32, f32), (u32, u32))> {
        lock(&self.shown).as_ref().and_then(|s| Some((s.page?, (s.texture.width(), s.texture.height()))))
    }

    /// Página saiu da área visível da lista ao rolar: confirma pendentes e descarta fila, mas preserva a última textura
    /// na GPU para a volta ao scroll não piscar vazio.
    fn pause(&self) {
        let (pending, drawn, owed) = {
            let mut slot = lock(&self.slot);
            slot.unseen = false;
            slot.hide_gen = slot.hide_gen.wrapping_add(1);
            (slot.data.take().map(|(_, id, _)| id), slot.drawn.take(), std::mem::take(&mut slot.owed))
        };
        for id in pending.into_iter().chain(drawn).chain(owed) { (self.ack)(id); }
    }

    /// Página fora da tela (bandeja, recolhida, aba oculta): solta a textura na GPU, descarta quadro ainda na fila e pede encolhimento dos buffers do pool.
    fn hide(&self) {
        *lock(&self.shown) = None;
        let (pending, drawn, owed) = {
            let mut slot = lock(&self.slot);
            slot.unseen = false;
            slot.hide_gen = slot.hide_gen.wrapping_add(1);
            slot.clear_gen = slot.clear_gen.wrapping_add(1);
            (slot.data.take().map(|(_, id, _)| id), slot.drawn.take(), std::mem::take(&mut slot.owed))
        };
        for id in pending.into_iter().chain(drawn).chain(owed) { (self.ack)(id); }
        self.pool.request_shrink();
    }

    fn close(&self) {
        *lock(&self.shown) = None;
        {
            let mut slot = lock(&self.slot);
            slot.closed = true;
            slot.unseen = false;
            slot.hide_gen = slot.hide_gen.wrapping_add(1);
            slot.clear_gen = slot.clear_gen.wrapping_add(1);
            slot.data = None;
            slot.drawn = None;
            slot.owed.clear();
        }
        self.pool.request_shrink();
    }

    /// Quadro que já está na placa: a página o desenhou numa textura dela, e aqui ele passa para a do app.
    fn copy_shared(&self, spec: &str, (page, top): Seen) -> Result<(), String> {
        let spec: Value = serde_json::from_str(spec).map_err(|e| e.to_string())?;
        // Solta a tranca antes de esperar a placa: a interface pinta com ela.
        let old = lock(&self.shown).as_ref().map(|s| (s.device.clone(), s.texture.clone()));
        let (device, texture) = unpremultiplied(&spec, old.clone())?;
        if old.is_none_or(|(_, old)| old != texture) { self.replaced.store(true, Ordering::SeqCst); }
        *lock(&self.shown) = Some(Shown { texture, device, page, top });
        Ok(())
    }

    fn upload(&self, data: &str, (page, top): Seen, bytes: &mut Vec<u8>, pixels: &mut Vec<u8>) -> Result<(), String> {
        if let Some(spec) = data.strip_prefix(SHARED) { return self.copy_shared(spec, (page, top)); }
        bytes.clear();
        base64::engine::general_purpose::STANDARD.decode_vec(data, bytes).map_err(|e| e.to_string())?;
        let (width, height) = decode_png_into(bytes, pixels)?;
        let (device, queue) = gpui_renderer_wgpu::WgpuContext::shared_device().ok_or("a GPUI não expôs o device wgpu")?;
        let mut shown = lock(&self.shown);
        // Mesma textura enquanto o tamanho e o device não mudam: a fila do wgpu ordena a escrita depois do último desenho.
        // Outro trecho da página vai em textura nova: o desenho guardado pinta a antiga no lugar antigo.
        let reuse = shown.as_ref().filter(|s| s.device == device && (s.top == top || !self.card.load(Ordering::Relaxed)) && s.texture.width() == width && s.texture.height() == height);
        if reuse.is_none() { self.replaced.store(true, Ordering::SeqCst); }
        let texture = match reuse {
            Some(s) => s.texture.clone(),
            None => device.create_texture(&wgpu::TextureDescriptor {
                label: Some("navegador"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }),
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * width), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        *shown = Some(Shown { texture, device, page, top });
        Ok(())
    }
}

/// A página vem com a cor multiplicada pela transparência, e a GPUI a quer inteira.
const UNPREMULTIPLY: &str = "
@group(0) @binding(0) var page: texture_2d<f32>;
@vertex fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4. - 1., f32(i >> 1u) * 4. - 1., 0., 1.);
}
@fragment fn plain(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let color = textureLoad(page, vec2<u32>(at.xy), 0);
    return vec4<f32>(color.rgb / max(color.a, 1. / 255.), color.a);
}";

/// Passa a textura de outro processo (`spec`, de `assistant-browser/main.cjs`) para uma do app, em `reuse` se ainda couber. Volta
/// só com a passagem terminada: depois disso a página desenha de novo na dela.
fn unpremultiplied(spec: &Value, reuse: Option<(wgpu::Device, wgpu::Texture)>) -> Result<(wgpu::Device, wgpu::Texture), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    static PIPELINE: Mutex<Option<(wgpu::Device, wgpu::TextureFormat, wgpu::RenderPipeline)>> = Mutex::new(None);
    let number = |key: &str| spec[key].as_u64().ok_or_else(|| format!("textura sem {key}"));
    let small = |key: &str| number(key).and_then(|n| i32::try_from(n).map_err(|e| format!("{key}: {e}")));
    let modifier: u64 = spec["modifier"].as_str().and_then(|m| m.parse().ok()).ok_or("textura sem modifier")?;
    let format = match spec["format"].as_str() {
        Some("bgra") => wgpu::TextureFormat::Bgra8Unorm,
        Some("rgba") => wgpu::TextureFormat::Rgba8Unorm,
        other => return Err(format!("formato de textura {other:?}")),
    };
    let owned = |fd: libc::c_long, what: &str| if fd < 0 { Err(format!("{what}: {}", std::io::Error::last_os_error())) } else {
        // SAFETY: o descritor acabou de ser criado para este processo.
        Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
    };
    // SAFETY: chamadas ao sistema sem ponteiros.
    let owner = owned(unsafe { libc::syscall(libc::SYS_pidfd_open, small("pid")?, 0) }, "pidfd_open")?;
    let fd = owned(unsafe { libc::syscall(libc::SYS_pidfd_getfd, owner.as_raw_fd(), small("fd")?, 0) }, "pidfd_getfd")?;
    // O Vulkan não espera sozinho quem ainda desenha nela.
    let mut busy = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: um descritor vivo, e o tamanho é o da lista.
    unsafe { libc::poll(&mut busy, 1, 100) };

    let (device, queue) = gpui_renderer_wgpu::WgpuContext::shared_device().ok_or("a GPUI não expôs o device wgpu")?;
    let (width, height) = (small("width")? as u32, small("height")? as u32);
    let most = device.limits().max_texture_dimension_2d;
    if width == 0 || height == 0 || width > most || height > most { return Err(format!("textura de {width}x{height}")); }
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let describe = |label, format, usage| wgpu::TextureDescriptor {
        label: Some(label), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[],
        texture_binding_view_dimension: None,
    };
    // SAFETY: o descritor e as medidas são os da textura que a página entregou, e ela só a solta depois da nossa confirmação.
    let source = unsafe {
        let hal = device.as_hal::<wgpu::hal::api::Vulkan>().ok_or("o app não está em Vulkan")?;
        let imported = hal.texture_from_dmabuf_fd(fd, &wgpu::hal::TextureDescriptor {
            label: Some("assistente"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
            usage: wgpu::wgt::TextureUses::RESOURCE, memory_flags: wgpu::hal::MemoryFlags::empty(), texture_binding_view_dimension: None, view_formats: vec![],
        }, modifier, number("stride")?, number("offset")?).map_err(|e| format!("importar textura: {e}"))?;
        drop(hal);
        device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(imported, &describe("assistente", format, wgpu::TextureUsages::TEXTURE_BINDING), wgpu::wgt::TextureUses::RESOURCE, true)
    };
    let target = wgpu::TextureFormat::Rgba8Unorm;
    let texture = reuse.filter(|(old, texture)| *old == device && texture.size() == size && texture.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT))
        .map_or_else(|| device.create_texture(&describe("navegador", target, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT)), |(_, texture)| texture);
    let pipeline = {
        let mut kept = lock(&PIPELINE);
        if kept.as_ref().is_none_or(|(old, of, _)| *old != device || *of != format) {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("assistente"), source: wgpu::ShaderSource::Wgsl(UNPREMULTIPLY.into()) });
            let made = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("assistente"), layout: None,
                vertex: wgpu::VertexState { module: &module, entry_point: Some("whole"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("plain"), compilation_options: Default::default(), targets: &[Some(target.into())] }),
                multiview_mask: None, cache: None,
            });
            *kept = Some((device.clone(), format, made));
        }
        kept.as_ref().map(|(_, _, pipeline)| pipeline.clone()).ok_or("sem pipeline")?
    };
    let bound = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("assistente"), layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&source.create_view(&Default::default())) }] });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let view = texture.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("assistente"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bound, &[]);
        pass.draw(0..3, 0..1);
    }
    let done = queue.submit([encoder.finish()]);
    device.poll(wgpu::PollType::Wait { submission_index: done, timeout: Some(Duration::from_millis(500)) }).map_err(|e| e.to_string())?;
    Ok((device, texture))
}

/// Decodifica PNG direto para RGBA reaproveitando `pixels`, sem alocar um `Vec` de megabytes por quadro.
fn decode_png_into(bytes: &[u8], pixels: &mut Vec<u8>) -> Result<(u32, u32), String> {
    use image::{ColorType, ImageDecoder, codecs::png::PngDecoder};
    let decoder = PngDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    let count = (width as usize).checked_mul(height as usize).ok_or("quadro PNG grande demais")?;
    let rgba_len = count.checked_mul(4).ok_or("quadro PNG grande demais")?;
    // O mesmo teto que o decodificador do `image` aplica sozinho, antes de alocar.
    if rgba_len > 512 * 1024 * 1024 { return Err("quadro PNG grande demais".into()); }
    match decoder.color_type() {
        ColorType::Rgba8 => {
            pixels.resize(rgba_len, 0);
            decoder.read_image(pixels).map_err(|e| e.to_string())?;
        }
        ColorType::Rgb8 => {
            let rgb_len = count.checked_mul(3).ok_or("quadro PNG grande demais")?;
            pixels.resize(rgba_len, 0);
            decoder.read_image(&mut pixels[..rgb_len]).map_err(|e| e.to_string())?;
            // Expande RGB → RGBA de trás para frente no mesmo buffer, sem segunda alocação.
            for i in (0..count).rev() {
                let (src, dst) = (i * 3, i * 4);
                pixels[dst + 3] = 255;
                pixels[dst + 2] = pixels[src + 2];
                pixels[dst + 1] = pixels[src + 1];
                pixels[dst] = pixels[src];
            }
        }
        _ => {
            let rgba = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?.into_rgba8();
            pixels.clear();
            pixels.extend_from_slice(&rgba.into_raw());
        }
    }
    Ok((width, height))
}

/// Início do erro de uma abertura cuja página em branco caiu antes de ficar pronta.
const BORN_DEAD: &str = "page_crashed_at_start";

/// Início do erro de um `adopt` cujo popup já tinha fechado.
pub const POPUP_GONE: &str = "popup_closed_before_adopted";

/// A janela da GPUI não entra: o Chromium não tem janela. Guarda os executores e a escala do monitor atual.
pub struct Starter {
    executor: ForegroundExecutor,
    background: BackgroundExecutor,
    scale: f32,
}

/// Mantém o Chromium compartilhado de pé enquanto existir, para a primeira página não esperar o processo nascer.
pub struct Warm { _browser: Rc<Browser> }

/// Resposta do CDP sem travar a interface, com o prazo das chamadas que bloqueavam.
async fn answer<T>(background: &BackgroundExecutor, method: &str, call: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let timer = background.timer(Duration::from_secs(10));
    match select(pin!(call), pin!(timer)).await {
        Either::Left((reply, _)) => reply,
        Either::Right(_) => Err(format!("{method}: o Chromium nao respondeu")),
    }
}

/// Documento do agente posto direto na página: HTML, largura da coluna e tema inicial.
type Document = (Rc<str>, f32, crate::browser::PageStyle);

type Publish = Rc<dyn Fn(&dyn Fn(&mut model::PageState))>;

type Popups = Rc<RefCell<Vec<String>>>;

/// Onde o alvo nasce.
enum Context {
    /// O padrão do Chromium: o perfil do painel, com os cookies e o login da pessoa.
    Profile,
    /// Próprio da página da conversa, fechado junto com ela.
    Own(String),
    /// O de um servidor remoto, com o SOCKS dele (`socks.rs`): dividido entre as sessões dele, nunca fechado aqui.
    Proxied(String),
}

impl Context {
    fn id(&self) -> Option<&str> { match self { Context::Profile => None, Context::Own(id) | Context::Proxied(id) => Some(id) } }
}

/// Espera o Chromium confirmar a volta do estado `frozen` para `active`; pronto na hora quando já estava ativa.
pub struct Wake(Option<futures::channel::oneshot::Receiver<()>>);

impl Wake {
    pub fn ready() -> Self { Self(None) }
}

impl Future for Wake {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        let Some(rx) = self.0.as_mut() else { return std::task::Poll::Ready(()) };
        match std::pin::Pin::new(rx).poll(cx) {
            std::task::Poll::Ready(_) => { self.0 = None; std::task::Poll::Ready(()) }
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}

pub struct Engine {
    session: Rc<Session>,
    /// Edita o estado da barra e o manda ao painel se mudou.
    publish: Publish,
    /// Último estado publicado: o painel o relê ao voltar a esta página depois de um popup.
    state: Rc<RefCell<model::PageState>>,
    target: String,
    window: i64,
    /// Altura da barra que o Chrome completo sem janela ainda desconta da janela (o shell não tem).
    decoration: f32,
    executor: ForegroundExecutor,
    background: BackgroundExecutor,
    surface: Arc<Surface>,
    placed: Cell<Option<(Size<Pixels>, f32)>>,
    /// Tamanho novo ainda aguardando `settle` (arrasto interrompido antes de aplicar).
    bounds_pending: Rc<Cell<bool>>,
    /// Instante do último resize: distingue mudança discreta de arrasto contínuo.
    last_resize: Cell<Option<std::time::Instant>>,
    /// Último `mouseMoved` coalescido e flag de envio agendado (máximo ~60 Hz no pipe CDP).
    pending_move: Rc<RefCell<Option<(f64, f64, &'static str, i32, u8)>>>,
    move_scheduled: Rc<Cell<bool>>,
    /// Conta os tamanhos pedidos durante um arrasto: só o último, parado por um instante, chega ao Chromium.
    resizes: Rc<Cell<u64>>,
    visible: Rc<Cell<bool>>,
    pressed: Cell<bool>,
    /// A página caiu ou se soltou com o Chromium vivo.
    dead: Rc<Cell<bool>>,
    /// Página oculta em descanso (`Page.setWebLifecycleState("frozen")`): acorda antes de mostrar, navegar ou agir.
    asleep: Rc<Cell<bool>>,
    /// Geração do descanso: impede que erro atrasado de um `frozen` desfaça um `wake` mais recente.
    sleep_gen: Rc<Cell<u64>>,
    /// Retorno ao estado `active` em voo: chamadores seguintes aguardam a mesma confirmação, sem duplicar CDP.
    waking: Rc<RefCell<Option<Vec<futures::channel::oneshot::Sender<()>>>>>,
    /// Conta pedidos de navegação: uma navegação mais antiga aguardando `wake` não sobrescreve outra mais nova.
    nav_gen: Rc<Cell<u64>>,
    /// Página e site da conversa: a escala do processo, em que o quadro sai; o painel segue a da janela.
    page_scale: Option<f32>,
    /// Zoom da tela cheia: a página vê `1/zoom` do espaço em densidade `zoom` vezes maior; o quadro não muda de tamanho.
    zoom: Cell<f32>,
    /// O quadro tem limite de altura: da página alta só um trecho é desenhado.
    slice: crate::browser::Slice,
    /// Popups anunciados por esta página e ainda vivos: fecham junto com ela, mesmo se ninguém os adotou.
    announced: Popups,
    context: Context,
    /// Exceções que a página da conversa lançou; o cartão manda a contagem ao diário.
    exceptions: Rc<Cell<u32>>,
    /// Canal dos downloads da aba (painel); o popup desta página baixa para a mesma aba. `None` na conversa.
    downloads: Option<DownloadSink>,
}

impl Engine {
    pub fn available() -> Result<(), String> { launch::find().map(|_| ()) }

    pub fn prepare(window: &Window, cx: &App) -> Result<Starter, String> {
        Ok(Starter { executor: cx.foreground_executor().clone(), background: cx.background_executor().clone(), scale: window.scale_factor() })
    }

    /// Sobe o Chromium do painel agora, sem esperar ele responder.
    pub fn warm(_window: &Window, cx: &App) -> Result<Warm, String> { Self::warm_kind(cx, Kind::Panel, 1.0) }

    /// Sobe o Chromium das páginas da conversa na escala nativa da janela, sem esperar ele responder.
    pub fn warm_pages(scale: f32, cx: &App) -> Result<Warm, String> { Self::warm_kind(cx, Kind::Pages, scale) }

    /// Segura o processo `Kind::Panel` por um instante para sobreviver à troca de motor sem fechar e reabrir o Chromium.
    pub fn hold_panel_briefly(cx: &App) { Browser::hold_panel_briefly(cx.foreground_executor(), cx.background_executor()); }

    /// Segura o processo `Kind::Pages` vivo por um intervalo curto após a última página sair.
    pub fn hold_pages_idle(cx: &App) { Browser::hold_pages_idle(cx.foreground_executor(), cx.background_executor()); }

    /// Solta o processo `Kind::Pages` em ociosidade (ex.: bandeja).
    pub fn drop_pages_idle() { Browser::drop_pages_idle(); }

    fn warm_kind(cx: &App, kind: Kind, scale: f32) -> Result<Warm, String> {
        Browser::shared_async(cx.foreground_executor(), cx.background_executor(), kind, scale).map(|browser| Warm { _browser: browser })
    }
}

impl Starter {
    /// O navegador do painel: sobe o Chromium (se ainda não há um) e abre o alvo desta sessão sem travar a interface.
    /// Os downloads caem num canal que ninguém lê.
    #[cfg(test)]
    pub fn start(self, events: async_channel::Sender<Event>) -> impl Future<Output = Result<Engine, String>> + use<> {
        self.start_in(None, events, DownloadSink::new(Rc::default(), async_channel::unbounded().0))
    }

    /// Com `proxy` (a porta do SOCKS de um servidor remoto e o bypass dela), o alvo nasce no contexto desse servidor:
    /// `localhost` é o de lá, pelo túnel; o resto vai direto (pessoa) ou também ao SOCKS (agente). Os downloads da
    /// página vão a `downloads`.
    pub fn start_in(self, proxy: Option<(u16, &'static str)>, events: async_channel::Sender<Event>, downloads: DownloadSink)
        -> impl Future<Output = Result<Engine, String>> + use<> {
        async move {
            self.fresh(Kind::Panel, async |browser| {
                let context = match proxy {
                    None => Context::Profile,
                    Some((port, bypass)) => Context::Proxied(answer(&self.background, "Target.createBrowserContext",
                        browser.proxied_context(port, bypass, &self.background)).await?),
                };
                self.open(browser, context, None, events.clone(), Some(downloads.clone())).await
            }).await
        }
    }

    /// Site de verdade na conversa: o mesmo perfil do painel (cookies e login), navegação livre dentro do site e popup
    /// no próprio alvo, como o painel. Nasce sem travar a interface.
    pub fn start_url(self, url: String, events: async_channel::Sender<Event>) -> impl Future<Output = Result<Engine, String>> + use<> {
        async move {
            let engine = self.fresh(Kind::Panel, async |browser| self.open(browser, Context::Profile, None, events.clone(), None).await).await?;
            engine.load(&url);
            Ok(engine)
        }
    }

    /// A página do assistente próprio, num Chromium só dela, com o login guardado no perfil dele. O microfone abre só para a
    /// origem configurada, sem perguntar; a página e o app conversam por `window.hangarAssistant` (`assistant_script`).
    pub fn start_assistant(self, site: crate::browser::AssistantSite, events: async_channel::Sender<Event>)
        -> impl Future<Output = Result<Engine, String>> + use<> {
        async move {
            let engine = match self.assistant(&site, &events).await {
                // O navegador fluido não abriu aqui: o de sempre assume.
                Err(e) if super::fluid::give_up(&e) => {
                    Browser::retire_assistant(&e);
                    self.assistant(&site, &events).await?
                }
                opened => opened?,
            };
            engine.load(&site.url);
            Ok(engine)
        }
    }

    async fn assistant(&self, site: &crate::browser::AssistantSite, events: &async_channel::Sender<Event>) -> Result<Engine, String> {
        self.fresh(Kind::Assistant, async |browser| {
            let shell = browser.is_shell();
            if !shell {
                self.browser_call(browser, "Browser.setPermission",
                    json!({"origin": site.origin, "permission": {"name": "microphone"}, "setting": "granted"})).await?;
            }
            let engine = self.open(browser, Context::Profile, None, events.clone(), None).await?;
            if let Some((cookies, profile)) = browser.take_logins() {
                // Com o chaveiro trancado a leitura espera a pessoa: a página não espera junto.
                let _ = select(pin!(super::carry::bring(browser, cookies, &self.background)), pin!(self.background.timer(Duration::from_secs(3)))).await;
                super::fluid::brought(&profile);
            }
            let (script, style) = (crate::browser::assistant_script(site, "window.hangarHost(m)"), site.style());
            let mut calls = vec![
                ("Runtime.enable", json!({})),
                ("Runtime.addBinding", json!({"name": "hangarHost"})),
                ("Page.addScriptToEvaluateOnNewDocument", json!({"source": script})),
                ("Page.addScriptToEvaluateOnNewDocument", json!({"source": crate::browser::NO_PASSKEY})),
                ("Emulation.setDefaultBackgroundColorOverride", style.backdrop()),
            ];
            calls.extend(style.media().map(|media| ("Emulation.setEmulatedMedia", media)));
            if shell {
                browser.guard_microphone(engine.session.id(), &site.origin);
                // Documento entregue por service worker não pausa no `Fetch` e escaparia do `mic_guard`; o desvio só
                // vale com o domínio Network ligado.
                calls.push(("Page.addScriptToEvaluateOnNewDocument", json!({"source": crate::browser::foreign_guard(&site.origin)})));
                calls.extend([("Network.enable", json!({})), ("Network.setBypassServiceWorker", json!({"bypass": true}))]);
            }
            let sent: Vec<_> = calls.into_iter().map(|(method, params)| (method, engine.session.call(method, params))).collect();
            for (method, call) in sent { answer(&self.background, method, call).await?; }
            Ok(engine)
        }).await
    }

    /// Página da conversa: alvo num contexto próprio (sem os cookies do painel) e documento posto direto, sem travar a
    /// interface. Sem `style.background` o fundo é transparente; com ele, opaco nessa cor.
    pub fn start_page(self, html: Rc<str>, width: f32, style: crate::browser::PageStyle, events: async_channel::Sender<Event>)
        -> impl Future<Output = Result<Engine, String>> + use<> {
        async move {
            self.fresh(Kind::Pages, async |browser| {
                let created = self.browser_call(browser, "Target.createBrowserContext", json!({"disposeOnDetach": true})).await?;
                let context = created["browserContextId"].as_str().ok_or("createBrowserContext sem id")?.to_owned();
                // O contexto próprio não herda a recusa do processo. Sem ela o download da página cairia na pasta do
                // usuário sem ninguém acompanhar: a página não abre, e o contexto sai.
                if let Err(e) = self.browser_call(browser, "Browser.setDownloadBehavior", json!({"behavior": "deny", "browserContextId": context})).await {
                    crate::log_line(&format!("[nav] recusa de download no contexto da pagina da conversa falhou: {e}"));
                    drop(browser.call(None, "Target.disposeBrowserContext", json!({"browserContextId": context})));
                    return Err(format!("recusa de download no contexto da pagina: {e}"));
                }
                let opened = self.open(browser, Context::Own(context.clone()), Some((html.clone(), width, style)), events.clone(), None).await;
                // Falhou no meio: fechar o contexto fecha junto o alvo que já tenha nascido nele.
                if opened.is_err() { drop(browser.call(None, "Target.disposeBrowserContext", json!({"browserContextId": context}))); }
                opened
            }).await
        }
    }

    /// Abre no Chromium compartilhado e, se ele morreu no meio ou não consegue mais criar página (o zygote caiu e toda
    /// página nova cai ao nascer), descarta esse processo e tenta uma vez num novo. Aberturas simultâneas esperam o mesmo
    /// processo novo: o `shared_async` devolve o que já está subindo.
    async fn fresh(&self, kind: Kind, open: impl AsyncFn(&Rc<Browser>) -> Result<Engine, String>) -> Result<Engine, String> {
        let browser = self.browser(kind).await?;
        match open(&browser).await {
            Err(e) if !browser.alive() || e.starts_with(BORN_DEAD) => {
                browser.retire(&e);
                open(&self.browser(kind).await?).await
            }
            opened => opened,
        }
    }

    async fn browser(&self, kind: Kind) -> Result<Rc<Browser>, String> {
        Browser::wait_previous_exit(kind, &self.background).await;
        let browser = Browser::shared_async(&self.executor, &self.background, kind, self.scale)?;
        browser.ready().await?;
        Ok(browser)
    }

    async fn browser_call(&self, browser: &Browser, method: &str, params: Value) -> Result<Value, String> {
        answer(&self.background, method, browser.call(None, method, params)).await
    }

    /// Alvo do painel (com `downloads`: JPEG na escala da tela) ou da conversa (PNG no dobro). Falhou depois de nascer:
    /// o alvo fecha aqui, que ninguém mais o conhece.
    async fn open(&self, browser: &Rc<Browser>, context: Context, document: Option<Document>, events: async_channel::Sender<Event>,
        downloads: Option<DownloadSink>) -> Result<Engine, String> {
        let panel = downloads.is_some();
        // A sincronização inicial dos cookies do Ardia leva ~100 ms com chaveiro destrancado; espera até 2 s para a
        // primeira aba já abrir logada sem travar o painel se o chaveiro estiver trancado.
        if panel && matches!(context, Context::Profile) {
            let _ = select(pin!(browser.ardia_sync()), pin!(self.background.timer(Duration::from_secs(2)))).await;
        }
        let mut create = json!({"url": "about:blank", "newWindow": true});
        if let Some(id) = context.id() { create["browserContextId"] = id.into(); }
        let created = self.browser_call(browser, "Target.createTarget", create).await?;
        let target = created["targetId"].as_str().ok_or("createTarget sem targetId")?.to_owned();
        // A placa que desenhou a página pode não ser a do app: melhor saber antes de mostrar uma tela vazia.
        if browser.is_fluid() {
            let spec = created["shared"].clone();
            self.background.spawn(async move { unpremultiplied(&spec, None).map(|_| ()) }).await?;
        }
        browser.own(&target, true);
        browser.close_initial();
        let opened = self.open_target(browser, &target, context, document, events, panel, panel, downloads).await;
        if opened.is_err() {
            browser.own(&target, false);
            drop(browser.call(None, "Target.closeTarget", json!({"targetId": target})));
        }
        opened
    }

    /// `popups`: popup de verdade que a página abrir vira `Event::Popup`, em vez de abrir nela mesma. `downloads`: para
    /// onde vão os downloads desta página, só no painel.
    #[allow(clippy::too_many_arguments)]
    async fn open_target(
        &self, browser: &Rc<Browser>, target: &str, context: Context, document: Option<Document>, events: async_channel::Sender<Event>,
        panel: bool, popups: bool, downloads: Option<DownloadSink>,
    ) -> Result<Engine, String> {
        let proxied = matches!(context, Context::Proxied(_));
        let session = Rc::new(answer(&self.background, "Target.attachToTarget", Session::attach_async(browser, target)).await?);
        // Caiu antes de haver ouvinte (renderer que nem subiu): sem isto o `Page.enable` espera o prazo inteiro.
        if browser.crashed(target) { return Err(format!("{BORN_DEAD}: a pagina caiu ao nascer")); }
        // Ouvintes antes de qualquer espera: a interface segue rodando, e o que a página mandar enquanto nasce (a altura,
        // um pedido pausado) não pode chegar sem dono.
        let state = Rc::new(RefCell::new(model::PageState::default()));
        let surface = Surface::new(events.clone(), browser.acker(session.id()));
        let sink = surface.clone();
        browser.sink(session.id(), Box::new(move |params| sink.frame(params)));
        let dead = Rc::new(Cell::new(false));
        let announced = Popups::default();
        // Página da conversa até o documento assentar: o diálogo dela ainda não tem cartão onde aparecer.
        let settling = Rc::new(Cell::new(document.is_some()));
        let publish = listen(&session, target, &state, &events, &self.executor, &dead, document.is_some(), popups.then_some(&announced), proxied, panel, &settling);
        let host = events.clone();
        let _ = session.on("Runtime.bindingCalled", move |params| {
            if params["name"] == "hangarHost" { let _ = host.try_send(Event::Host(params["payload"].as_str().unwrap_or("").to_owned())); }
        });
        let exceptions = Rc::new(Cell::new(0u32));
        if document.is_some() {
            let count = exceptions.clone();
            let _ = session.on("Runtime.exceptionThrown", move |_| count.set(count.get().saturating_add(1)));
        }
        // Falhou aqui: quem fecha o alvo é o `open`, o único que chama.
        match self.setup_target(browser, &session, target, &document, proxied).await {
            // Página em branco que cai antes de nascer não é a página: é o Chromium que não consegue mais criá-las.
            Err(e) if dead.get() => { surface.close(); Err(format!("{BORN_DEAD}: a pagina caiu ao nascer ({e})")) }
            _ if dead.get() => { surface.close(); Err(format!("{BORN_DEAD}: a pagina caiu ao nascer")) }
            Ok((window, decoration)) => Ok({
                settling.set(false);
                if panel && let Some(sink) = downloads.clone() {
                    browser.take_downloads(target, context.id(), move |download| sink.send(download));
                }
                Engine {
                session, publish, state, announced, target: target.to_owned(), window, decoration, executor: self.executor.clone(), background: self.background.clone(),
                surface, dead, asleep: Rc::new(Cell::new(false)), sleep_gen: Rc::new(Cell::new(0)), waking: Rc::default(), nav_gen: Rc::new(Cell::new(0)),
                page_scale: (!panel).then(|| browser.scale()), context, placed: Cell::new(None), bounds_pending: Rc::default(), last_resize: Cell::new(None),
                pending_move: Rc::default(), move_scheduled: Rc::default(), resizes: Rc::default(), visible: Rc::default(),
                pressed: Cell::new(false), zoom: Cell::new(1.), slice: Default::default(), exceptions, downloads,
            }}),
            Err(e) => { surface.close(); Err(e) }
        }
    }

    /// Janela, domínios e documento do alvo; devolve a janela e o desconto da barra.
    /// Comandos independentes saem juntos no pipe antes do `.await` para evitar dezenas de roundtrips em série.
    async fn setup_target(&self, browser: &Rc<Browser>, session: &Session, target: &str, document: &Option<Document>, proxied: bool)
        -> Result<(i64, f32), String> {
        let win_call = browser.call(None, "Browser.getWindowForTarget", json!({"targetId": target}));
        let page_en = session.call("Page.enable", json!({}));
        // Queda do renderer chega só por aqui (`Inspector.targetCrashed`, na sessão da página).
        let insp_en = session.call("Inspector.enable", json!({}));
        let doc_calls = document.as_ref().map(|(_, _, style)| {
            let rt_en = session.call("Runtime.enable", json!({}));
            let bind = session.call("Runtime.addBinding", json!({"name": "hangarHost"}));
            let bg_ov = session.call("Emulation.setDefaultBackgroundColorOverride", style.backdrop());
            let media = style.media().map(|params| session.call("Emulation.setEmulatedMedia", params));
            let tree = session.call("Page.getFrameTree", json!({}));
            (rt_en, bind, bg_ov, media, tree)
        });
        // Várias páginas abertas não disputam o foco: `focus`/`release_focus` contam com isto.
        let focus_en = session.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        // Aplica o User-Agent antes da 1ª navegação (e em popups OAuth): esperar o `Controller::start` deixava a
        // primeira requisição sair como `HeadlessChrome`.
        let ua_ov = if document.is_none() {
            let agent = crate::browser::control::desktop_agent(&browser.version());
            agent["userAgent"].as_str().is_some_and(|u| !u.is_empty()).then(|| session.call("Emulation.setUserAgentOverride", agent))
        } else {
            None
        };
        browser.release_auto_session(target);
        // Mesma regra de endereço do painel: só web (http/https sem usuário e senha); o resto não carrega. Na resposta, o
        // redirecionamento do servidor para app da máquina (`Location: slack://…`), que o `EXTERNAL_SCHEMES_JS` não vê.
        let mut patterns = vec![json!({"resourceType": "Document", "requestStage": "Request"})];
        let external = document.is_none().then(|| {
            patterns.push(json!({"resourceType": "Document", "requestStage": "Response"}));
            session.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": &*SITE_SCRIPTS, "runImmediately": true}))
        });
        // Com SOCKS, `0.0.0.0` e `[::]` iriam direto a este computador: todo pedido a eles para e vira `localhost`.
        if proxied { patterns.extend(["*://0.0.0.0*", "*://[::]*"].map(|p| json!({"urlPattern": p, "requestStage": "Request"}))); }
        let fetch_en = session.call("Fetch.enable", json!({"patterns": patterns}));

        let window = answer(&self.background, "Browser.getWindowForTarget", win_call).await?["windowId"]
            .as_i64().ok_or("getWindowForTarget sem windowId")?;
        answer(&self.background, "Page.enable", page_en).await?;
        answer(&self.background, "Inspector.enable", insp_en).await?;
        let frame = if let Some((rt_en, bind, bg_ov, media, tree)) = doc_calls {
            answer(&self.background, "Runtime.enable", rt_en).await?;
            answer(&self.background, "Runtime.addBinding", bind).await?;
            answer(&self.background, "Emulation.setDefaultBackgroundColorOverride", bg_ov).await?;
            if let Some(call) = media { answer(&self.background, "Emulation.setEmulatedMedia", call).await?; }
            answer(&self.background, "Page.getFrameTree", tree).await?["frameTree"]["frame"]["id"].as_str().unwrap_or_default().to_owned()
        } else {
            String::new()
        };
        answer(&self.background, "Emulation.setFocusEmulationEnabled", focus_en).await?;
        if let Some(ua_ov) = ua_ov { answer(&self.background, "Emulation.setUserAgentOverride", ua_ov).await?; }
        answer(&self.background, "Fetch.enable", fetch_en).await?;
        if let Some(call) = external { answer(&self.background, "Page.addScriptToEvaluateOnNewDocument", call).await?; }

        let (width, height) = document.as_ref().map_or((1280, 800), |(_, width, _)| (width.round() as i64, 600));
        let bounds_call = browser.call(None, "Browser.setWindowBounds", json!({"windowId": window, "bounds": {"width": width, "height": height}}));
        answer(&self.background, "Browser.setWindowBounds", bounds_call).await?;
        // Só o Chrome completo pode ter barra de janela mesmo em headless.
        let decoration = if browser.is_shell() { 0. } else {
            let measured = answer(&self.background, "Runtime.evaluate",
                session.call("Runtime.evaluate", json!({"expression": "outerHeight-innerHeight", "returnByValue": true}))).await?;
            measured["result"]["value"].as_f64().unwrap_or(0.).max(0.) as f32
        };
        if let Some((html, _, style)) = document {
            let mut current = *style;
            while let Some(media) = current.refresh_media(crate::theme::is_dark()) {
                answer(&self.background, "Emulation.setEmulatedMedia", session.call("Emulation.setEmulatedMedia", media)).await?;
            }
            let set_doc = session.call("Page.setDocumentContent", json!({"frameId": frame, "html": &**html}));
            answer(&self.background, "Page.setDocumentContent", set_doc).await?;
        }
        Ok((window, decoration))
    }
}

/// A página adotada já tinha mostrado um documento antes de haver ouvinte nela: download nela é dela, não de quem a abriu.
async fn shown_before(starter: &Starter, engine: &Engine, browser: &Browser, target: &str) {
    let Ok(history) = answer(&starter.background, "Page.getNavigationHistory", engine.session.call("Page.getNavigationHistory", json!({}))).await else { return };
    let current = history["currentIndex"].as_u64().and_then(|i| history["entries"].get(i as usize)).and_then(|e| e["url"].as_str());
    if !matches!(current, None | Some("" | "about:blank")) { browser.mark_shown(target); }
}

/// `window.open` pediu janela, não aba: a regra do HTML ("popup window is requested"), que o Chromium já aplicou ao
/// listar no `Page.windowOpen` só as barras visíveis. Aba traz as cinco; `width=…`, `popup` e afins tiram alguma.
fn is_popup_window(features: &Value) -> bool {
    let shown: Vec<&str> = features.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    ["menubar", "toolbar", "status", "scrollbars", "resizable"].iter().any(|bar| !shown.contains(bar))
}

/// Página que esta abriu. Com `popups` (as abas do painel): popup de verdade vira `Event::Popup`, e o resto (link
/// `_blank`, `window.open` sem janela) aba nova, `Event::NewTab`. Sem: o endereço dela abre nesta mesma página. Página que nenhum navegador do app abriu (popup `noopener`, sem dono) fecha: sem painel,
/// ninguém veria o JS dela rodando.
fn watch_new_pages(session: &Rc<Session>, main: &str, events: &async_channel::Sender<Event>, popups: Option<&Popups>) {
    // Popup de verdade: o `window.open` pediu janela e a página guarda a referência (`canAccessOpener`). É o login OAuth,
    // que só termina com o `postMessage` ao `window.opener`. O `Page.windowOpen` chega antes do alvo nascer.
    let popup_asked = Rc::new(Cell::new(false));
    // `window.open()` sem endereço: a página escreve no documento vazio e ele nunca navega. Link `_blank` que vira
    // download traz o endereço do arquivo, e esse continua esperando.
    let blank_asked = Rc::new(Cell::new(false));
    if popups.is_some() {
        let (asked, blank) = (popup_asked.clone(), blank_asked.clone());
        let _ = session.on("Page.windowOpen", move |params| {
            asked.set(is_popup_window(&params["windowFeatures"]));
            blank.set(matches!(params["url"].as_str(), Some("" | "about:blank")));
        });
    }
    let tabs = popups.is_some();
    let (weak, m, closing) = (Rc::downgrade(session), main.to_owned(), Rc::new(RefCell::new(HashSet::<String>::new())));
    for event in ["Target.targetCreated", "Target.targetInfoChanged"] {
        let (weak, m, closing, asked, events, announced) = (weak.clone(), m.clone(), closing.clone(), popup_asked.clone(), events.clone(), popups.cloned());
        let blank_asked = blank_asked.clone();
        session.watch(event, move |params| {
            let info = &params["targetInfo"];
            let Some(id) = info["targetId"].as_str() else { return };
            let Some(session) = weak.upgrade() else { return };
            let browser = session.browser();
            let (opener, url) = (info["openerId"].as_str().unwrap_or(""), info["url"].as_str().unwrap_or(""));
            // Sem opener só nasce do `createTarget` de outra sessão do app, que o anuncia antes de responder e de marcá-lo
            // como dela: fechá-lo derrubava a abertura dela e o Chromium inteiro. Popup, mesmo `noopener`, traz o opener.
            if info["type"] != "page" || opener.is_empty() || browser.owns(id) { return; }
            let mine = opener == m;
            // Só o nascimento conta: o pedido é do último `window.open`, e um alvo antigo ainda sem endereço não o leva.
            let (popup, blank) = if mine && event == "Target.targetCreated" { (asked.take(), blank_asked.take()) } else { (false, false) };
            if popup && info["canAccessOpener"] == true {
                browser.own(id, true);
                if let Some(announced) = &announced { announced.borrow_mut().push(id.to_owned()); }
                let _ = events.try_send(Event::Popup(id.to_owned()));
                return;
            }
            let empty = url.is_empty() || url == "about:blank";
            // Aberta por esta página: espera o endereço chegar, menos a vazia pedida assim, que não vai navegar. Por outra
            // do app: o navegador dela cuida.
            if (mine && empty && !(blank && tabs)) || (!mine && browser.owns(opener)) { return; }
            // Aba nova: fica com o app desde já, e o painel a adota pelo alvo (ou, sem lugar, a abre aqui: `open_here`).
            if mine && tabs {
                browser.own(id, true);
                let _ = events.try_send(Event::NewTab(NewTab { target: id.to_owned() }));
                return;
            }
            if !closing.borrow_mut().insert(id.to_owned()) { return; }
            if mine { drop(session.call("Page.navigate", json!({"url": url}))); }
            drop(browser.call(None, "Target.closeTarget", json!({"targetId": id})));
        });
    }
    session.watch("Target.targetDestroyed", move |params| {
        if let Some(id) = params["targetId"].as_str() { closing.borrow_mut().remove(id); }
    });
}

/// A resposta de um documento no Chromium do assistente: a câmera e a tela ficam negadas em toda página, pela política dela
/// mesma, e o microfone também fora da origem configurada. `None` deixa a resposta como veio.
fn mic_guard(origin: &str, paused: &Value) -> Option<Value> {
    let status = paused["responseStatusCode"].as_i64()?;
    let url = url::Url::parse(paused["request"]["url"].as_str()?).ok()?;
    // Redirecionamento não vira documento: o destino passa por aqui de novo.
    if (300..400).contains(&status) { return None; }
    let own = url.origin().ascii_serialization() == origin;
    let mut headers: Vec<Value> = paused["responseHeaders"].as_array().into_iter().flatten()
        .filter(|h| own || !h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("permissions-policy"))).cloned().collect();
    // Na origem configurada a política que a página já tem continua valendo; na chave repetida, a última vence.
    let value = if own { "camera=(), display-capture=()" } else { "microphone=(), camera=(), display-capture=()" };
    headers.push(json!({"name": "Permissions-Policy", "value": value}));
    // Sem frase o CDP recusa o código fora do padrão (522 de um túnel) e a carga fica presa.
    let phrase = paused["responseStatusText"].as_str().filter(|text| !text.is_empty()).unwrap_or("Unknown");
    Some(json!({"requestId": paused["requestId"], "responseCode": status, "responsePhrase": phrase, "responseHeaders": headers}))
}

/// Para onde o documento redireciona (`Location`, já resolvido contra o endereço pedido), lido na pausa da resposta.
fn redirect_target(paused: &Value) -> Option<String> {
    if !paused["responseStatusCode"].as_u64().is_some_and(|status| (300..400).contains(&status)) { return None; }
    let location = paused["responseHeaders"].as_array()?.iter()
        .find(|h| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("location")))?["value"].as_str()?;
    let base = url::Url::parse(paused["request"]["url"].as_str()?).ok()?;
    Some(base.join(location).ok()?.into())
}

/// Título de um `TargetInfo`. Sem `<title>` o Chromium devolve o endereço, às vezes sem `http://` e sem a barra do fim
/// (`127.0.0.1:8799`): aí não há título, e a barra mostra o nome do app.
fn shown_title(info: &Value) -> String {
    let (title, url) = (info["title"].as_str().unwrap_or(""), info["url"].as_str().unwrap_or(""));
    let bare = url.strip_prefix("http://").unwrap_or(url);
    if title == url || title == bare || title == bare.trim_end_matches('/') { String::new() } else { title.to_owned() }
}

/// Estado da barra (endereço, título, carregando, voltar/avançar), diálogos e janelas novas. `block_documents`:
/// o frame principal não navega para documento nenhum (a página da conversa já nasce com o seu).
#[allow(clippy::too_many_arguments)]
fn listen(
    session: &Rc<Session>, target: &str, state: &Rc<RefCell<model::PageState>>, events: &async_channel::Sender<Event>, executor: &ForegroundExecutor,
    dead: &Rc<Cell<bool>>, block_documents: bool, popups: Option<&Popups>, proxied: bool, downloads: bool, settling: &Rc<Cell<bool>>,
) -> Publish {
    let publish: Publish = {
        let (state, events) = (state.clone(), events.clone());
        Rc::new(move |edit: &dyn Fn(&mut model::PageState)| {
            let mut page = state.borrow_mut();
            let before = page.clone();
            edit(&mut page);
            if *page != before { let _ = events.try_send(Event::State(page.clone())); }
        })
    };
    let history = {
        let (session, publish, executor) = (Rc::downgrade(session), publish.clone(), executor.clone());
        Rc::new(move || {
            let Some(session) = session.upgrade() else { return };
            let (call, publish) = (session.call("Page.getNavigationHistory", json!({})), publish.clone());
            executor.spawn(async move {
                let Ok(h) = call.await else { return };
                let (index, count) = (h["currentIndex"].as_i64().unwrap_or(0), h["entries"].as_array().map_or(0, Vec::len) as i64);
                publish(&|page| { page.can_back = index > 0; page.can_forward = index + 1 < count; });
            }).detach();
        })
    };
    let main = target.to_owned();
    // O Chromium só avisa o alvo (`targetInfoChanged`) na troca de documento, antes de ler o `<title>`, e não avisa
    // quando o título muda: ele é relido do alvo quando a página carrega.
    let title = {
        let (session, publish, executor, main) = (Rc::downgrade(session), publish.clone(), executor.clone(), main.clone());
        Rc::new(move || {
            let Some(session) = session.upgrade() else { return };
            let (call, publish) = (session.browser().call(None, "Target.getTargetInfo", json!({"targetId": main})), publish.clone());
            executor.spawn(async move {
                let Ok(info) = call.await else { return };
                let title = shown_title(&info["targetInfo"]);
                publish(&|page| page.title = title.clone());
            }).detach();
        })
    };
    for event in ["Page.domContentEventFired", "Page.loadEventFired"] {
        let t = title.clone();
        let _ = session.on(event, move |_| t());
    }
    let (p, h) = (publish.clone(), history.clone());
    let _ = session.on("Page.frameNavigated", move |params| {
        let frame = &params["frame"];
        if !frame["parentId"].is_null() { return; }
        // Página de erro do Chromium: o endereço é o que não abriu (`unreachableUrl`), e o erro da carga fica.
        let failed = frame["unreachableUrl"].as_str().filter(|u| !u.is_empty());
        let url = failed.unwrap_or(frame["url"].as_str().unwrap_or("")).to_owned();
        let keep = failed.is_some();
        // A página de erro de uma navegação bloqueada traz o aviso do bloqueio: ele fica com ela.
        p(&|page| { page.url = Some(url.clone()); page.unreachable = keep; page.dialog = None; if !keep { page.error = None; page.notice = None; } });
        h();
    });
    let (p, h, m) = (publish.clone(), history.clone(), main.clone());
    let _ = session.on("Page.navigatedWithinDocument", move |params| {
        if params["frameId"] != m.as_str() { return; }
        let url = params["url"].as_str().unwrap_or("").to_owned();
        p(&|page| page.url = Some(url.clone()));
        h();
    });
    for (event, loading) in [("Page.frameStartedLoading", true), ("Page.frameStoppedLoading", false)] {
        let (p, m) = (publish.clone(), main.clone());
        let _ = session.on(event, move |params| if params["frameId"] == m.as_str() { p(&|page| page.loading = loading) });
    }
    let (weak, p, m, ev) = (Rc::downgrade(session), publish.clone(), main.clone(), events.clone());
    let _ = session.on("Fetch.requestPaused", move |params| {
        let Some(session) = weak.upgrade() else { return };
        let (id, url) = (params["requestId"].clone(), params["request"]["url"].as_str().unwrap_or("").to_owned());
        // Pausa na resposta: o documento segue, menos o que redireciona para app da máquina. `Aborted` deixa a página onde
        // está, sem a tela de erro.
        if !params["responseStatusCode"].is_null() || !params["responseErrorReason"].is_null() {
            // Recusado (`smb:`, `ms-msdt:`) também não segue: o Chromium abriria o diálogo invisível que trava a aba.
            let Some(target) = redirect_target(&params).filter(|t| model::outside_browser(t)) else {
                return drop(match session.browser().mic_origin(session.id()).and_then(|origin| mic_guard(&origin, &params)) {
                    Some(guarded) => session.call("Fetch.continueResponse", guarded),
                    None => session.call("Fetch.continueRequest", json!({"requestId": id})),
                });
            };
            drop(session.call("Fetch.failRequest", json!({"requestId": id, "errorReason": "Aborted"})));
            if let Some(app) = model::external_url(&target) { let _ = ev.try_send(Event::External(app)); }
            return;
        }
        // `Aborted` deixa a página onde está; `BlockedByClient` a trocaria pela tela de erro do Chromium.
        if block_documents && params["frameId"] == m.as_str() {
            return drop(session.call("Fetch.failRequest", json!({"requestId": id, "errorReason": "Aborted"})));
        }
        if model::allowed_request(&url) {
            let mut go = json!({"requestId": id});
            if proxied && let Some(local) = crate::port_forward::localhost_url(&url) { go["url"] = local.into(); }
            return drop(session.call("Fetch.continueRequest", go));
        }
        drop(session.call("Fetch.failRequest", json!({"requestId": id, "errorReason": "BlockedByClient"})));
        // Bloqueio é aviso, não tela de falha: tentar de novo bloquearia de novo.
        if params["frameId"] == m.as_str() {
            let text = crate::i18n::tr("browser_blocked").replace("{url}", &url);
            p(&|page| { page.notice = Some(text.clone()); page.notice_seq += 1; });
        }
    });
    // As navegações que o `SITE_SCRIPTS` cancelou: texto copiado ou endereço de app da máquina.
    if !block_documents {
        let ev = events.clone();
        let _ = session.on("Page.frameScheduledNavigation", move |params| {
            let Some(url) = params["url"].as_str() else { return };
            if let Some(text) = copied_text(url) { let _ = ev.try_send(Event::Copied(text)); }
            else if let Some(app) = model::external_url(url) { let _ = ev.try_send(Event::External(app)); }
        });
    }
    // O diálogo fica aberto até alguém responder: o agente (verbo `dialog`) ou a pessoa (caixa do painel). Testar
    // um "Excluir? OK/Cancelar" exige escolher. Passam sozinhos o `beforeunload`, que travaria a navegação, e o diálogo
    // da página da conversa antes de o documento assentar (`settling`), que seguraria o `setDocumentContent` sem cartão
    // onde aparecer: `alert` passa, `confirm` e `prompt` voltam cancelados.
    let (weak, p, settling) = (Rc::downgrade(session), publish.clone(), settling.clone());
    let _ = session.on("Page.javascriptDialogOpening", move |params| {
        let kind = params["type"].as_str().unwrap_or("").to_owned();
        if kind == "beforeunload" || settling.get() {
            if let Some(session) = weak.upgrade() { drop(session.call("Page.handleJavaScriptDialog", model::loading_dialog_answer(&kind))); }
            return;
        }
        let dialog = model::Dialog { kind, message: params["message"].as_str().unwrap_or("").chars().take(500).collect(),
            default: params["defaultPrompt"].as_str().unwrap_or("").to_owned() };
        p(&|page| page.dialog = Some(dialog.clone()));
    });
    let p = publish.clone();
    let _ = session.on("Page.javascriptDialogClosed", move |_| p(&|page| page.dialog = None));
    // O painel baixa (o `Browser` acompanha e avisa a aba). A página da conversa recusa, e sem aviso o clique parecia não
    // fazer nada; a aberta por endereço divide o Chromium do painel, e o download dela é cancelado por não ter aba dona.
    if !downloads {
        let p = publish.clone();
        let _ = session.on("Page.downloadWillBegin", move |params| {
            let file = params["suggestedFilename"].as_str().filter(|f| !f.is_empty()).or(params["url"].as_str()).unwrap_or("").to_owned();
            let text = crate::i18n::tr("browser_download_denied").replace("{file}", &file);
            p(&|page| { page.notice = Some(text.clone()); page.notice_seq += 1; });
        });
    }
    let (p, m) = (publish.clone(), main.clone());
    session.watch("Target.targetInfoChanged", move |params| {
        let info = &params["targetInfo"];
        if info["targetId"] == m.as_str() {
            let title = shown_title(info);
            p(&|page| page.title = title.clone());
        }
    });
    watch_new_pages(session, &main, events, popups);
    let (closed, m, announced) = (events.clone(), main.clone(), popups.cloned());
    session.watch("Target.targetDestroyed", move |params| {
        let Some(id) = params["targetId"].as_str() else { return };
        if let Some(announced) = &announced { announced.borrow_mut().retain(|p| p != id); }
        if id == m { let _ = closed.try_send(Event::Closed); }
    });
    let p = publish.clone();
    session.watch(CLOSED, move |_| p(&|page| { page.loading = false; page.dialog = None; page.error = Some(crate::i18n::tr("browser_err_closed")); }));
    // A página caiu com o Chromium vivo: sem isto o painel congela no último quadro, calado.
    let fell: Rc<dyn Fn(&str, &Value)> = {
        let (weak, p, dead) = (Rc::downgrade(session), publish.clone(), dead.clone());
        Rc::new(move |event, params| {
            if dead.replace(true) { return; }
            eprintln!("[nav] a pagina caiu ({event} {params})");
            if let Some(session) = weak.upgrade() { session.fail_pending(); }
            p(&|page| { page.loading = false; page.dialog = None; page.error = Some(crate::i18n::tr("browser_err_crashed")); });
        })
    };
    // Renderer morto por fora (sem zygote) só manda `Inspector.detached`, e o `Page.enable` pendente nunca responde.
    for event in ["Inspector.targetCrashed", "Inspector.detached"] {
        let f = fell.clone();
        let _ = session.on(event, move |params| f(event, &params));
    }
    for (event, key, id) in [("Target.targetCrashed", "targetId", main.clone()), ("Target.detachedFromTarget", "sessionId", session.id().to_owned())] {
        let f = fell.clone();
        session.watch(event, move |params| { if params[key] == id.as_str() { f(event, &params); } });
    }
    publish
}

impl Engine {
    pub fn alive(&self) -> bool { self.session.browser().alive() && !self.dead.get() }

    pub fn page(&self) -> model::PageState { self.state.borrow().clone() }

    /// Motor próprio no popup anunciado por `Event::Popup`, com o `window.opener` dele intacto. Popup aberto por ele
    /// abre nele mesmo; falhou, o alvo fecha aqui. O download do popup é da aba desta página.
    pub fn adopt(&self, target: String, events: async_channel::Sender<Event>) -> impl Future<Output = Result<Engine, String>> + use<> {
        self.adopt_as(target, events, self.downloads.clone(), false)
    }

    /// Motor próprio na aba anunciada por `Event::NewTab`: o contexto desta (perfil ou servidor remoto), o mesmo preparo
    /// de uma aba aberta pelo painel, abas e popups próprios, e os downloads indo a `downloads`. O controlador desta não
    /// muda. Fechada antes de ser adotada: `POPUP_GONE`, como o popup.
    pub fn adopt_tab(&self, target: String, events: async_channel::Sender<Event>, downloads: DownloadSink)
        -> impl Future<Output = Result<Engine, String>> + use<> {
        self.adopt_as(target, events, Some(downloads), true)
    }

    /// A página que viraria aba não cabe (o painel já tem o máximo): o endereço dela abre nesta, e ela fecha.
    pub fn open_here(&self, target: &str) {
        let browser = self.session.browser().clone();
        let (wake, turn, nav_gen) = (self.wake(), self.bump_nav(), self.nav_gen.clone());
        let (info, session, target) = (browser.call(None, "Target.getTargetInfo", json!({"targetId": target})), Rc::downgrade(&self.session), target.to_owned());
        self.executor.spawn(async move {
            wake.await;
            let url = info.await.ok().and_then(|i| i["targetInfo"]["url"].as_str().map(str::to_owned));
            if nav_gen.get() == turn && let (Some(url), Some(session)) = (url.filter(|u| !u.is_empty() && u != "about:blank"), session.upgrade()) {
                drop(session.call("Page.navigate", json!({"url": url})));
            }
            drop(browser.call(None, "Target.closeTarget", json!({"targetId": target})));
        }).detach();
    }

    /// O Cancelar do painel; o fim chega ao canal de downloads com `Canceled`. O futuro diz se o Chromium recusou.
    pub fn cancel_download(&self, guid: &str) -> impl Future<Output = Result<(), String>> + use<> { self.session.browser().cancel_download(guid) }

    /// Fecha a página que a página de uma aba abriu, quando essa aba já fechou e ninguém vai adotá-la.
    pub fn close_orphan(target: &str) { Browser::close_orphan(target); }

    fn adopt_as(&self, target: String, events: async_channel::Sender<Event>, downloads: Option<DownloadSink>, tab: bool)
        -> impl Future<Output = Result<Engine, String>> + use<> {
        let starter = Starter { executor: self.executor.clone(), background: self.background.clone(), scale: self.page_scale.unwrap_or(1.0) };
        let browser = self.session.browser().clone();
        // O popup nasce no contexto de quem o abriu: o do servidor remoto continua com a troca do `0.0.0.0`.
        let context = match &self.context { Context::Proxied(id) => Context::Proxied(id.clone()), _ => Context::Profile };
        async move {
            let opened = starter.open_target(&browser, &target, context, None, events, true, tab, downloads).await;
            if let Ok(engine) = &opened { shown_before(&starter, engine, &browser, &target).await; }
            let info = browser.call(None, "Target.getTargetInfo", json!({"targetId": target})).await;
            match (opened, info) {
                // O popup navegou antes de haver sessão nele: o endereço e o título vêm do alvo.
                (Ok(engine), Ok(info)) => {
                    let info = &info["targetInfo"];
                    let url = info["url"].as_str().unwrap_or("").to_owned();
                    let title = shown_title(info);
                    (engine.publish)(&|page| { page.url = Some(url.clone()); page.title = title.clone(); });
                    Ok(engine)
                }
                (Ok(engine), Err(e)) => {
                    eprintln!("[nav] popup sem endereco na adocao: {e}");
                    Ok(engine)
                }
                (Err(e), info) => {
                    // Login que se resolve sozinho fecha o popup antes de ele ser adotado: não é falha.
                    if info.is_err_and(|i| i.contains("No target with given id")) { return Err(format!("{POPUP_GONE}: {e}")); }
                    drop(browser.call(None, "Target.closeTarget", json!({"targetId": target})));
                    Err(e)
                }
            }
        }
    }

    /// A sessão do painel, para o controlador do hangar-preview.
    pub fn cdp(&self) -> Rc<Session> { self.session.clone() }

    /// O pipe e a página visível desta sessão, para o cliente CDP de fora (`/cdp/browser`).
    pub fn port(&self) -> (super::pipe::Port, String) { (self.session.browser().port(), self.target.clone()) }

    /// Sessão própria para a tela remota do celular: o screencast dela tem o tamanho do aparelho, sem mexer no do painel.
    pub fn viewer_session(&self) -> impl Future<Output = Result<Rc<Session>, String>> + use<> {
        let wake = self.wake();
        let (browser, target, background) = (self.session.browser().clone(), self.target.clone(), self.background.clone());
        async move {
            wake.await;
            let session = answer(&background, "Target.attachToTarget", Session::attach_async(&browser, &target)).await?;
            answer(&background, "Page.enable", session.call("Page.enable", json!({}))).await?;
            Ok(Rc::new(session))
        }
    }

    fn send(&self, method: &str, params: Value) { drop(self.session.call(method, params)); }

    /// Página está congelada ou esperando o Chromium confirmar a volta a `active`.
    pub fn is_asleep(&self) -> bool { self.asleep.get() || self.waking.borrow().is_some() }

    /// Página oculta e ociosa: solta o foco emulado e congela o ciclo de vida (`frozen`) para parar JS e timers.
    /// Quem for mostrar, navegar ou agir acorda antes (`wake`): aba congelada nunca pode navegar.
    pub fn sleep(&self) {
        if self.visible.get() || !self.alive() || self.is_asleep() { return; }
        self.asleep.set(true);
        let generation = self.sleep_gen.get().wrapping_add(1);
        self.sleep_gen.set(generation);
        drop(self.session.call("Emulation.setFocusEmulationEnabled", json!({"enabled": false})));
        let freeze = self.session.call("Page.setWebLifecycleState", json!({"state": "frozen"}));
        let (asleep, sleep_gen, session, background) = (self.asleep.clone(), self.sleep_gen.clone(), Rc::downgrade(&self.session), self.background.clone());
        self.executor.spawn(async move {
            if let Err(e) = answer(&background, "Page.setWebLifecycleState", freeze).await
                && sleep_gen.get() == generation && asleep.replace(false) {
                eprintln!("[nav] aba oculta nao congelou: {e}");
                if let Some(session) = session.upgrade() {
                    drop(session.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true})));
                }
            }
        }).detach();
    }

    /// Acorda a página congelada e devolve `Wake`, que só completa após o Chromium confirmar `active` e foco emulado.
    /// Seguro descartar sem `.await`: a tarefa interna conclui a volta e libera outros chamadores que aguardem.
    pub fn wake(&self) -> Wake {
        if let Some(waiters) = self.waking.borrow_mut().as_mut() {
            let (tx, rx) = futures::channel::oneshot::channel();
            waiters.push(tx);
            return Wake(Some(rx));
        }
        if !self.asleep.replace(false) { return Wake::ready(); }
        self.sleep_gen.set(self.sleep_gen.get().wrapping_add(1));
        let (tx, rx) = futures::channel::oneshot::channel();
        *self.waking.borrow_mut() = Some(vec![tx]);
        let active = self.session.call("Page.setWebLifecycleState", json!({"state": "active"}));
        let focus = self.session.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        let (waking, background) = (self.waking.clone(), self.background.clone());
        self.executor.spawn(async move {
            if let Err(e) = answer(&background, "Page.setWebLifecycleState", active).await {
                eprintln!("[nav] aba oculta nao acordou: {e}");
            }
            if let Err(e) = answer(&background, "Emulation.setFocusEmulationEnabled", focus).await {
                eprintln!("[nav] foco emulado nao voltou ao acordar: {e}");
            }
            if let Some(waiters) = waking.borrow_mut().take() {
                for tx in waiters { let _ = tx.send(()); }
            }
        }).detach();
        Wake(Some(rx))
    }

    /// Roda um script na página sem esperar o resultado.
    pub fn evaluate(&self, expression: &str) { self.send("Runtime.evaluate", json!({"expression": expression})); }

    /// Pede algo à página do assistente. Vale como gesto da pessoa, que apertou o atalho: a página pode tocar som.
    pub fn assistant_action(&self, action: &str) {
        self.send("Runtime.evaluate", json!({"expression": crate::browser::assistant_call(action), "userGesture": true}));
    }

    /// Entrega a chave à página do assistente (`assistant_access`).
    pub fn assistant_access(&self, origin: &str, key: Option<(&str, &str)>) { self.evaluate(&crate::browser::assistant_access(origin, key)); }

    pub fn hide_scrollbars(&self, hidden: bool) { self.send("Emulation.setScrollbarsHidden", json!({"hidden": hidden})); }

    /// Atualiza a cor de fundo padrão do alvo (opaca atrás do cartão, ou transparente).
    pub fn set_page_style(&self, style: crate::browser::PageStyle) {
        self.send("Emulation.setDefaultBackgroundColorOverride", style.backdrop());
        if let Some(media) = style.media() { self.send("Emulation.setEmulatedMedia", media); }
    }

    async fn finish_load(call: impl Future<Output = Result<Value, String>>, publish: Publish, target: String) {
        // Falha de rede: o Chromium mostra a página de erro dele, e a barra o motivo.
        // ABORTED = a página não saiu do lugar (download, 204, navegação trocada por outra); BLOCKED_BY_CLIENT já
        // virou aviso no `Fetch.requestPaused`. Nenhum dos dois traz página de erro que limpe o erro depois.
        let error = match call.await {
            Ok(r) => r["errorText"].as_str().filter(|e| !e.is_empty() && !e.ends_with("ERR_ABORTED") && !e.ends_with("ERR_BLOCKED_BY_CLIENT"))
                .map(|e| crate::browser::model::load_error(e, &target)),
            Err(e) => Some(crate::browser::model::load_error(&e, &target)),
        };
        if let Some(error) = error { publish(&|page| { page.loading = false; page.error = Some(error.clone()); }); }
    }

    fn bump_nav(&self) -> u64 {
        let next = self.nav_gen.get().wrapping_add(1);
        self.nav_gen.set(next);
        next
    }

    pub fn load(&self, url: &str) {
        // `0.0.0.0` vira `localhost` antes de navegar: a página fica com a origem e os cookies de `localhost`.
        let local = matches!(self.context, Context::Proxied(_)).then(|| crate::port_forward::localhost_url(url)).flatten();
        let target = local.as_deref().unwrap_or(url).to_owned();
        let (publish, turn) = (self.publish.clone(), self.bump_nav());
        if self.is_asleep() {
            let (wake, session, nav_gen) = (self.wake(), Rc::downgrade(&self.session), self.nav_gen.clone());
            self.executor.spawn(async move {
                wake.await;
                if nav_gen.get() != turn { return; }
                let Some(session) = session.upgrade() else { return };
                Self::finish_load(session.call("Page.navigate", json!({"url": target})), publish, target).await;
            }).detach();
        } else {
            let call = self.session.call("Page.navigate", json!({"url": target}));
            self.executor.spawn(Self::finish_load(call, publish, target)).detach();
        }
    }

    pub fn back(&self) { self.history_step(-1); }
    pub fn forward(&self) { self.history_step(1); }
    pub fn reload(&self) {
        let turn = self.bump_nav();
        if self.is_asleep() {
            let (wake, session, nav_gen) = (self.wake(), Rc::downgrade(&self.session), self.nav_gen.clone());
            self.executor.spawn(async move {
                wake.await;
                if nav_gen.get() != turn { return; }
                if let Some(session) = session.upgrade() { drop(session.call("Page.reload", json!({}))); }
            }).detach();
        } else {
            self.send("Page.reload", json!({}));
        }
    }
    pub fn stop(&self) { self.send("Page.stopLoading", json!({})); }

    /// Exceções da página da conversa desde que o motor nasceu; o painel não conta.
    pub fn page_exceptions(&self) -> u32 { self.exceptions.get() }

    /// Responde o diálogo aberto; o `javascriptDialogClosed` tira a caixa do painel.
    pub fn answer_dialog(&self, accept: bool, text: Option<&str>) -> impl std::future::Future<Output = Result<(), String>> + 'static + use<> {
        let mut params = json!({"accept": accept});
        if let Some(text) = text { params["promptText"] = text.into(); }
        let call = self.session.call("Page.handleJavaScriptDialog", params);
        async move { call.await.map(|_| ()) }
    }

    fn history_step(&self, step: i64) {
        let (wake, turn, nav_gen, session) = (self.wake(), self.bump_nav(), self.nav_gen.clone(), Rc::downgrade(&self.session));
        self.executor.spawn(async move {
            wake.await;
            if nav_gen.get() != turn { return; }
            let Some(session) = session.upgrade() else { return };
            let Ok(h) = session.call("Page.getNavigationHistory", json!({})).await else { return };
            if nav_gen.get() != turn { return; }
            let index = h["currentIndex"].as_i64().unwrap_or(0) + step;
            let Some(entry) = usize::try_from(index).ok().and_then(|i| h["entries"].get(i)) else { return };
            drop(session.call("Page.navigateToHistoryEntry", json!({"entryId": entry["id"]})));
        }).detach();
    }

    fn fit(&self, size: Size<Pixels>, scale: f32) -> Fit {
        // Densidade emulada acima da do processo não chega ao quadro: a página só rasterizaria pixels jogados fora.
        let frame_scale = self.page_scale.unwrap_or(scale);
        Fit { session: self.session.clone(), window: self.window, decoration: self.decoration,
            w: f32::from(size.width), h: f32::from(size.height), frame_scale, zoom: self.zoom.get() }
    }

    /// Zoom da página em tela cheia. Aplicado na hora, sem a espera do arrasto; quando a série de cliques assenta, o
    /// screencast reinicia para mandar o quadro do zoom final.
    pub fn set_zoom(&self, zoom: f32) {
        let zoom = crate::browser::valid_zoom(zoom);
        if self.zoom.replace(zoom) == zoom { return; }
        // Avança a contagem: um ajuste de arrasto ainda esperando levaria o zoom antigo e desfaria este.
        let turn = self.resizes.get() + 1;
        self.resizes.set(turn);
        // Escondida, invalida `placed` para o próximo `place` reaplicar bounds/metrics com o zoom novo sem ligar o screencast agora.
        if !self.visible.get() {
            self.placed.set(None);
            return;
        }
        let Some((size, scale)) = self.placed.get() else { return };
        let fit = self.fit(size, scale);
        fit.apply(true);
        self.bounds_pending.set(false);
        self.settle(turn, fit, false, None);
    }

    /// Página parada não manda quadro sozinha, e o que o screencast manda ao ser pedido pode sair antes do relayout, no
    /// tamanho ou zoom anterior. Depois de assentar, se nada mudou e a página segue à vista: aplica o tamanho (`apply`,
    /// durante arrasto contínuo) e só reinicia o screencast se nenhum quadro no tamanho pedido tiver chegado.
    fn settle(&self, turn: u64, fit: Fit, apply: bool, wake: Option<Wake>) {
        let (resizes, visible, background, surface, bounds_pending) =
            (self.resizes.clone(), self.visible.clone(), self.background.clone(), self.surface.clone(), self.bounds_pending.clone());
        let current = move || resizes.get() == turn && visible.get();
        let wait = move || background.timer(Duration::from_millis(RESIZE_SETTLE_MS));
        self.executor.spawn(async move {
            if apply {
                wait().await;
                if !current() { return; }
                fit.apply(true);
                bounds_pending.set(false);
            }
            wait().await;
            if let Some(wake) = wake { wake.await; }
            if !current() { return; }
            if !fit.matches(surface.shown_frame_size()) { fit.restart(); }
        }).detach();
    }

    /// Chamado na pintura da página, a cada quadro visível.
    pub fn place(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        self.slice.whole();
        self.draw(bounds, false, window);
    }

    /// Página inteira num cartão de qualquer altura: o quadro tem no máximo `slice` px e acompanha a parte à vista.
    pub fn place_card(&self, bounds: Bounds<Pixels>, slice: f32, window: &mut Window) {
        self.surface.card.store(true, Ordering::Relaxed);
        let height = f32::from(bounds.size.height);
        let slice = slice.min(height);
        let shown = lock(&self.surface.shown).as_ref().map_or(0., |s| s.top);
        if let Some(script) = self.slice.follow(height, slice, shown, crate::browser::visible_part(bounds, window)) { self.evaluate(&script); }
        self.draw(Bounds { size: gpui_kit::size(bounds.size.width, gpui_kit::px(slice)), ..bounds }, true, window);
    }

    /// A página informou outra altura (`Slice::resized`).
    pub fn page_resized(&self) { self.slice.resized(); }

    /// Começo do trecho pintado, em px da página.
    pub fn card_top(&self) -> f32 { self.slice.top() }

    fn draw(&self, bounds: Bounds<Pixels>, card: bool, window: &mut Window) {
        let scale = window.scale_factor();
        let prev = self.placed.get();
        let resized = prev != Some((bounds.size, scale));
        let first = !self.visible.replace(true);
        if resized { self.placed.set(Some((bounds.size, scale))); }
        if first || resized {
            let wake = (first && self.is_asleep()).then(|| self.wake());
            let fit = self.fit(bounds.size, scale);
            let turn = self.resizes.get() + 1;
            self.resizes.set(turn);
            let now = std::time::Instant::now();
            let dragging = resized && !first
                && self.last_resize.replace(Some(now)).is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(RESIZE_SETTLE_MS));
            if first {
                // Só pula `bounds/metrics` se o tamanho atual já foi aplicado; volta de `hide()` mantém `settle`.
                let needs_bounds = resized || prev.is_none() || self.bounds_pending.get();
                fit.apply(needs_bounds);
                if needs_bounds { self.bounds_pending.set(false); }
                if needs_bounds || wake.is_some() || !fit.matches(self.surface.shown_frame_size()) {
                    self.settle(turn, fit, false, wake);
                }
            } else if !dragging {
                // Mudança discreta (ex.: aba alterando a altura): aplica na hora; `settle` só reinicia se o quadro não vier.
                fit.apply(true);
                self.bounds_pending.set(false);
                self.settle(turn, fit, false, wake);
            } else {
                // Durante um arrasto contínuo o Chromium só recebe o tamanho em que ele parou.
                self.bounds_pending.set(true);
                self.settle(turn, fit, true, wake);
            }
        }
        // Antes de ler: um quadro que chegue no meio ainda avisa a tela.
        self.surface.seen();
        let device = gpui_renderer_wgpu::WgpuContext::shared_device().map(|(device, _)| device);
        let shown = {
            let mut latest = lock(&self.surface.shown);
            if latest.as_ref().is_some_and(|s| Some(&s.device) != device.as_ref()) { *latest = None; }
            latest.as_ref().map(|s| (s.texture.clone(), s.page, s.top))
        };
        let Some((texture, page, top)) = shown else { return };
        let bounds = if card { self.slice.paint_at(bounds, top) } else { bounds };
        // Tela emulada pelo `layout` do agente: o painel já encaixou a moldura na proporção dela, e o quadro estica até
        // ela. Fora isso o quadro fica no tamanho da página que ele mostra (vezes o zoom da tela cheia), que nem sempre é
        // o da moldura (resize em curso).
        let zoom = self.zoom.get();
        let frame = page.filter(|_| !self.session.viewport.held.get()).map(|(w, h)| (w * zoom, h * zoom))
            .unwrap_or((f32::from(bounds.size.width), f32::from(bounds.size.height)));
        window.paint_surface(crate::browser::frame_rect(bounds, frame, scale), Arc::new(texture));
    }

    /// A tela desenhou o último quadro: o próximo já pode ser decodificado.
    pub fn frame_seen(&self) { self.surface.seen(); }

    /// A textura mudou desde a última pergunta: um desenho guardado ainda mostraria a antiga.
    pub fn texture_replaced(&self) -> bool { self.surface.replaced.swap(false, Ordering::SeqCst) }

    /// Para o screencast mantendo a textura na GPU para a volta não piscar vazio.
    pub fn pause(&self) {
        if self.visible.replace(false) { self.send("Page.stopScreencast", json!({})); }
        self.surface.pause();
    }

    /// Página fora da tela (bandeja, recolhida, aba oculta): sem screencast, sem a textura na GPU e com os buffers de decodificação encolhidos.
    pub fn hide(&self) {
        if self.visible.replace(false) { self.send("Page.stopScreencast", json!({})); }
        self.surface.hide();
    }

    /// Esta página vira a aba da frente da janela dela no Chromium. A aba que um link `_blank` abriu nasce na janela da
    /// página que o abriu, e a que fica atrás não compõe quadro: sem screencast e com o `captureScreenshot` parado.
    pub fn bring_to_front(&self) { self.send("Page.bringToFront", json!({})); }

    /// `at` relativo à origem da página, em px lógicos. Botão esquerdo, com os modificadores do clique.
    pub fn pointer(&self, kind: Pointer, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) { self.mouse(kind, MouseButton::Left, at, clicks, modifiers) }

    /// Envia imediatamente um `mouseMoved` coalescido antes de clique, roda ou teclado.
    fn flush_move(&self) {
        if let Some((x, y, button, buttons, mods)) = self.pending_move.borrow_mut().take() {
            self.send("Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y, "button": button, "buttons": buttons,
                "clickCount": 0, "modifiers": mods}));
        }
    }

    /// Qualquer botão, com os modificadores. O `clickCount` da soltura repete o do aperto: sem ele o Chromium não
    /// dispara `dblclick`. Arrasto só se acompanha com o esquerdo. `mouseMoved` é coalescido a ~60 Hz.
    pub fn mouse(&self, kind: Pointer, button: MouseButton, at: Point<Pixels>, clicks: usize, modifiers: &Modifiers) {
        let at = crate::browser::unzoom(self.slice.local(at), self.zoom.get());
        let (x, y) = (f32::from(at.x) as f64, f32::from(at.y) as f64);
        let (name, bit) = match button { MouseButton::Right => ("right", 2), MouseButton::Middle => ("middle", 4), _ => ("left", 1) };
        let left = name == "left";
        let mods = modifier_bits(modifiers);
        if kind == Pointer::Move {
            let (btn, btns) = if self.pressed.get() { ("left", 1) } else { ("none", 0) };
            *self.pending_move.borrow_mut() = Some((x, y, btn, btns, mods));
            if !self.move_scheduled.replace(true) {
                let (pending, scheduled, session, background) = (self.pending_move.clone(), self.move_scheduled.clone(), Rc::downgrade(&self.session), self.background.clone());
                self.executor.spawn(async move {
                    background.timer(Duration::from_millis(16)).await;
                    scheduled.set(false);
                    if let (Some((x, y, button, buttons, mods)), Some(session)) = (pending.borrow_mut().take(), session.upgrade()) {
                        drop(session.call("Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y, "button": button, "buttons": buttons,
                            "clickCount": 0, "modifiers": mods})));
                    }
                }).detach();
            }
            return;
        }
        self.flush_move();
        let (kind, button, buttons, clicks) = match kind {
            Pointer::Down => { if left { self.pressed.set(true) } ("mousePressed", name, bit, clicks.max(1)) }
            Pointer::Up => { if left { self.pressed.set(false) } ("mouseReleased", name, 0, clicks.max(1)) }
            Pointer::Move => unreachable!(),
        };
        self.send("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "buttons": buttons,
            "clickCount": clicks, "modifiers": mods}));
    }

    /// `delta` em px lógicos; `delta.y > 0` avança a página. Quem chama já inverteu o sinal da GPUI.
    pub fn wheel(&self, at: Point<Pixels>, delta: Point<Pixels>) { self.scroll(at, delta, &Modifiers::default()) }

    /// Com modificadores: Ctrl+roda é zoom da página e Shift+roda rola de lado.
    pub fn scroll(&self, at: Point<Pixels>, delta: Point<Pixels>, modifiers: &Modifiers) {
        self.flush_move();
        let (at, delta) = (crate::browser::unzoom(self.slice.local(at), self.zoom.get()), crate::browser::unzoom(delta, self.zoom.get()));
        self.send("Input.dispatchMouseEvent", json!({
            "type": "mouseWheel", "x": f32::from(at.x), "y": f32::from(at.y),
            "deltaX": f32::from(delta.x), "deltaY": f32::from(delta.y), "button": "none", "modifiers": modifier_bits(modifiers),
        }));
    }

    pub fn key(&self, down: bool, keystroke: &Keystroke) {
        self.flush_move();
        if let Some(event) = key_event(down, keystroke) { self.send("Input.dispatchKeyEvent", event); }
    }

    pub fn insert_text(&self, text: &str) {
        self.flush_move();
        self.send("Input.insertText", json!({"text": text}));
    }

    /// A página finge estar sempre focada (`setFocusEmulationEnabled`): o foco do painel não precisa ir a ela.
    pub fn focus(&self, _focused: bool) {}
    pub fn release_focus(&self) {}
}

const RESIZE_SETTLE_MS: u64 = 120;

/// Viewport CSS e densidade com zoom: o quadro continua com os mesmos pixels, a página é que vê menos (ou mais) espaço.
fn zoomed_metrics(w: f32, h: f32, frame_scale: f32, zoom: f32) -> (u32, u32, f32) {
    let zoom = crate::browser::valid_zoom(zoom);
    ((w / zoom).round() as u32, (h / zoom).round() as u32, frame_scale * zoom)
}

/// Confere se o quadro já na GPU tem tanto o tamanho lógico (`metadata`) quanto os pixels esperados do screencast.
fn frame_matches_target(
    shown: Option<((f32, f32), (u32, u32))>,
    want_page: (u32, u32),
    process_scale: f32,
    cap: (i64, i64),
) -> bool {
    let Some(((page_w, page_h), (tex_w, tex_h))) = shown else { return false };
    let (want_w, want_h) = (want_page.0 as f32, want_page.1 as f32);
    if (page_w - want_w).abs() > 2. || (page_h - want_h).abs() > 2. { return false; }
    let raw_w = (want_w * process_scale).max(1.);
    let raw_h = (want_h * process_scale).max(1.);
    let ratio = (cap.0.max(1) as f32 / raw_w).min(cap.1.max(1) as f32 / raw_h).min(1.);
    let (want_px_w, want_px_h) = (raw_w * ratio, raw_h * ratio);
    (tex_w as f32 - want_px_w).abs() <= 3. && (tex_h as f32 - want_px_h).abs() <= 3.
}

/// Tamanho e escala da página no painel, e como pedir ao Chromium.
struct Fit { session: Rc<Session>, window: i64, decoration: f32, w: f32, h: f32, frame_scale: f32, zoom: f32 }

impl Fit {
    fn apply(&self, resized: bool) {
        let Fit { session, window, decoration, w, h, frame_scale, zoom } = self;
        if resized {
            let size = json!({"width": w.round() as i64, "height": (h + decoration).round() as i64});
            drop(session.browser().call(None, "Browser.setWindowBounds", json!({"windowId": window, "bounds": size})));
            // Só a janela nova não muda a página no Chromium sem janela, e depois de redimensionar o quadro chegava no
            // tamanho antigo, esticado; em tela 1,25 sem a densidade dela o quadro também era esticado. Com layout pedido
            // pelo agente o tamanho é dele: o do painel só fica guardado, para o `layout desktop` voltar ao atual.
            let viewport = &session.viewport;
            let (width, height, density) = zoomed_metrics(*w, *h, *frame_scale, *zoom);
            viewport.panel.set(Some((width, height, density)));
            if !viewport.held.get() {
                drop(session.call("Emulation.setDeviceMetricsOverride", json!({
                    "width": width, "height": height, "deviceScaleFactor": density, "mobile": false,
                })));
            }
            // Sem parar antes, o Chromium mantém o `maxWidth`/`maxHeight` do screencast anterior e reduz quadros maiores.
            drop(session.call("Page.stopScreencast", json!({})));
        }
        let (pw, ph) = self.screencast_cap();
        // PNG: o painel tem que mostrar a página como o navegador mostra; JPEG borrava o texto.
        let params = json!({"format": "png", "maxWidth": pw, "maxHeight": ph, "everyNthFrame": 1});
        drop(session.call("Page.startScreencast", params));
    }

    /// Para e reabre o screencast com os mesmos parâmetros: o Chromium manda o quadro atual mesmo com a página parada.
    fn restart(&self) {
        drop(self.session.call("Page.stopScreencast", json!({})));
        self.apply(false);
    }

    fn matches(&self, shown: Option<((f32, f32), (u32, u32))>) -> bool {
        if self.session.viewport.held.get() { return false; }
        let (want_w, want_h, _) = zoomed_metrics(self.w, self.h, self.frame_scale, self.zoom);
        frame_matches_target(shown, (want_w, want_h), self.session.browser().scale(), self.screencast_cap())
    }

    fn screencast_cap(&self) -> (i64, i64) {
        ((self.w * self.frame_scale).round().max(1.) as i64, (self.h * self.frame_scale).round().max(1.) as i64)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.surface.close();
        self.session.browser().drop_downloads(&self.target);
        for popup in self.announced.take() { drop(self.session.browser().call(None, "Target.closeTarget", json!({"targetId": popup}))); }
        drop(self.session.browser().call(None, "Target.closeTarget", json!({"targetId": self.target})));
        if let Context::Own(context) = &self.context {
            drop(self.session.browser().call(None, "Target.disposeBrowserContext", json!({"browserContextId": context})));
        }
    }
}

#[cfg(test)]
mod tests {
    // Sem `super::*`: o glob da gpui_kit traz um `test` próprio que sombreia o `#[test]` da std.
    use super::Slot;
    use serde_json::json;

    #[test]
    fn decode_png_reuses_buffer_for_rgba_and_rgb_frames() {
        use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
        let mut rgba_png = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 3, Rgba([10, 20, 30, 128])))
            .write_to(&mut std::io::Cursor::new(&mut rgba_png), ImageFormat::Png).unwrap();
        let mut rgb_png = Vec::new();
        DynamicImage::ImageRgb8(RgbImage::from_pixel(4, 3, Rgb([40, 50, 60])))
            .write_to(&mut std::io::Cursor::new(&mut rgb_png), ImageFormat::Png).unwrap();

        let mut pixels = Vec::with_capacity(64);
        let ptr_before = pixels.as_ptr();
        assert_eq!(super::decode_png_into(&rgba_png, &mut pixels).unwrap(), (4, 3));
        assert_eq!(pixels.as_ptr(), ptr_before, "RGBA8 reaproveita a capacidade existente");
        assert_eq!(&pixels[..4], &[10, 20, 30, 128]);

        assert_eq!(super::decode_png_into(&rgb_png, &mut pixels).unwrap(), (4, 3));
        assert_eq!(pixels.as_ptr(), ptr_before, "RGB8 expande in-place sem realocar");
        assert_eq!(pixels.len(), 4 * 3 * 4);
        assert!(pixels.chunks_exact(4).all(|p| p == [40, 50, 60, 255]));
    }

    #[test]
    fn only_the_latest_frame_is_decoded_after_the_last_one_was_drawn() {
        let mut slot = Slot::default();
        let frame = |d: &str| Some((d.to_owned(), serde_json::Value::Null, (None, 0.)));
        slot.data = frame("a");
        slot.data = frame("b");
        assert_eq!(slot.next().map(|f| f.0).as_deref(), Some("b"), "o quadro trocado antes de decodificar não volta");
        slot.unseen = true;
        slot.data = frame("c");
        slot.data = frame("d");
        assert_eq!(slot.next(), None, "quadro anterior ainda não desenhado: espera");
        slot.unseen = false;
        assert_eq!(slot.next().map(|f| f.0).as_deref(), Some("d"));
        assert_eq!(slot.next(), None);
    }

    #[test]
    fn page_size_comes_from_the_frame_metadata() {
        let meta = json!({"deviceWidth": 718, "deviceHeight": 485, "pageScaleFactor": 1});
        assert_eq!(super::page_size(&meta), Some((718., 485.)));
        assert_eq!(super::page_size(&json!({})), None);
        assert_eq!(super::page_size(&json!({"deviceWidth": 0, "deviceHeight": 485})), None);
    }

    /// Listas como o Chromium manda no `Page.windowOpen` (conferidas no headless-shell e no Chrome completo).
    /// Sem `<title>` o Chromium devolve o endereço como título, inteiro ou sem `http://` e sem a barra do fim.
    #[test]
    fn a_page_outside_the_assistant_origin_answers_without_microphone() {
        let paused = |url: &str, status: i64| serde_json::json!({"requestId": "r1", "request": {"url": url}, "responseStatusCode": status,
            "responseHeaders": [{"name": "permissions-policy", "value": "microphone=*"}, {"name": "Set-Cookie", "value": "a=1"}]});
        let guard = |url, status| super::mic_guard("https://assistant.test", &paused(url, status));
        let own = guard("https://assistant.test/talk?hangar=1", 200).unwrap();
        let last = own["responseHeaders"].as_array().unwrap().last().unwrap();
        assert_eq!(own["responsePhrase"], "Unknown", "sem frase o motor recusa um código como o 522");
        assert_eq!(last["value"], "camera=(), display-capture=()", "a origem configurada perde a câmera e a tela, não o microfone");
        assert!(guard("https://login.test/", 302).is_none(), "o redirecionamento segue");
        for outside in ["https://login.test/", "http://assistant.test/", "https://assistant.test:8443/"] {
            let guarded = guard(outside, 200).expect(outside);
            let headers = guarded["responseHeaders"].as_array().unwrap();
            let policies: Vec<&str> = headers.iter().filter(|h| h["name"].as_str().unwrap().eq_ignore_ascii_case("permissions-policy"))
                .map(|h| h["value"].as_str().unwrap()).collect();
            assert!(matches!(policies[..], [one] if one.contains("microphone=()")), "{outside}: {policies:?}");
            assert!(headers.iter().any(|h| h["name"] == "Set-Cookie"), "o login dela segue valendo");
        }
    }

    #[test]
    fn an_address_given_as_title_is_no_title() {
        let info = |url: &str, title: &str| json!({"url": url, "title": title});
        assert_eq!(super::shown_title(&info("http://127.0.0.1:8799/", "127.0.0.1:8799")), "");
        assert_eq!(super::shown_title(&info("http://127.0.0.1:8799/teste.html", "127.0.0.1:8799/teste.html")), "");
        assert_eq!(super::shown_title(&info("https://site.test/a", "https://site.test/a")), "");
        assert_eq!(super::shown_title(&info("http://127.0.0.1:8799/", "Teste abas e download")), "Teste abas e download");
    }

    /// O Chromium só manda `targetInfoChanged` na troca de documento, antes de ler o `<title>`: o título chega quando a
    /// página carrega, relido do alvo.
    #[::gpui::test]
    fn the_title_is_read_from_the_target_when_the_page_loads(cx: &mut ::gpui::TestAppContext) {
        use std::{cell::{Cell, RefCell}, rc::Rc};
        let (session, _reader) = super::Session::contract_peer("S");
        let (events, _received) = async_channel::unbounded();
        let state = Rc::new(RefCell::new(crate::browser::model::PageState::default()));
        let executor = cx.foreground_executor().clone();
        let _publish = super::listen(&session, "MAIN", &state, &events, &executor, &Rc::new(Cell::new(false)), false, None, false, true, &Rc::new(Cell::new(false)));
        let target = |title: &str| json!({"targetInfo": {"targetId": "MAIN", "type": "page", "url": "http://127.0.0.1:8799/", "title": title}});
        session.contract_browser_event("Target.targetInfoChanged", target("127.0.0.1:8799"));
        assert_eq!(state.borrow().title, "", "na troca de documento o título ainda é o endereço");
        session.contract_event("Page.loadEventFired", json!({"timestamp": 1.0}));
        session.contract_answer(target("Teste abas e download"));
        cx.run_until_parked();
        assert_eq!(state.borrow().title, "Teste abas e download");
    }

    /// Página da conversa antes de o documento assentar: o diálogo é respondido na hora (`alert` passa, `confirm` e
    /// `prompt` voltam cancelados) e não vai ao cartão, que ainda não existe. Depois de assentar, vai à caixa e espera.
    #[::gpui::test]
    fn a_dialog_before_the_document_settles_is_answered_at_once(cx: &mut ::gpui::TestAppContext) {
        use std::{cell::{Cell, RefCell}, rc::Rc};
        let (session, reader) = super::Session::contract_peer("S");
        let (events, _received) = async_channel::unbounded();
        let state = Rc::new(RefCell::new(crate::browser::model::PageState::default()));
        let executor = cx.foreground_executor().clone();
        let settling = Rc::new(Cell::new(true));
        let publish = super::listen(&session, "MAIN", &state, &events, &executor, &Rc::new(Cell::new(false)), true, None, false, false, &settling);
        let opening = |kind: &str| json!({"type": kind, "message": "Excluir tudo?", "defaultPrompt": "x"});
        for kind in ["alert", "confirm", "prompt"] { session.contract_event("Page.javascriptDialogOpening", opening(kind)); }
        assert_eq!(state.borrow().dialog, None, "na carga nada vai ao cartão");
        settling.set(false);
        session.contract_event("Page.javascriptDialogOpening", opening("confirm"));
        assert_eq!(state.borrow().dialog.as_ref().map(|d| d.kind.as_str()), Some("confirm"), "assentado, a caixa espera alguém");
        drop((publish, session));
        let answers: Vec<serde_json::Value> = super::super::pipe::written(reader).into_iter()
            .filter(|m| m["method"] == "Page.handleJavaScriptDialog").map(|m| m["params"].clone()).collect();
        assert_eq!(answers, [json!({"accept": true}), json!({"accept": false}), json!({"accept": false})], "o confirm assentado não responde sozinho");
    }

    /// Endereço de app da máquina: o redirecionamento do servidor (`Location: slack://…`) não navega e vai ao sistema, e a
    /// navegação que o `EXTERNAL_SCHEMES_JS` cancelou na página chega pelo `frameScheduledNavigation`. Esquema recusado
    /// (`smb:`) também não navega, e não vai a lugar nenhum. O resto segue.
    #[::gpui::test]
    fn an_address_of_a_machine_app_goes_to_the_system_and_the_page_stays(cx: &mut ::gpui::TestAppContext) {
        use std::{cell::{Cell, RefCell}, rc::Rc};
        use crate::browser::Event;
        let (session, reader) = super::Session::contract_peer("S");
        let (events, received) = async_channel::unbounded();
        let state = Rc::new(RefCell::new(crate::browser::model::PageState::default()));
        let executor = cx.foreground_executor().clone();
        let publish = super::listen(&session, "MAIN", &state, &events, &executor, &Rc::new(Cell::new(false)), false, None, false, true, &Rc::new(Cell::new(false)));
        let paused = |id: &str, status: u64, location: &str| json!({"requestId": id, "frameId": "MAIN", "resourceType": "Document",
            "request": {"url": "https://slack.test/login"}, "responseStatusCode": status, "responseHeaders": [{"name": "Location", "value": location}]});
        session.contract_event("Fetch.requestPaused", paused("R1", 302, "slack://T1/magic-login/abc"));
        session.contract_event("Fetch.requestPaused", paused("R2", 302, "/workspace-signin"));
        session.contract_event("Fetch.requestPaused", paused("R3", 200, ""));
        session.contract_event("Fetch.requestPaused", paused("R4", 302, "smb://host/share"));
        for url in ["mailto:x@y.z", "https://slack.test/outra"] {
            session.contract_event("Page.frameScheduledNavigation", json!({"frameId": "MAIN", "reason": "scriptInitiated", "url": url}));
        }
        let opened: Vec<String> = std::iter::from_fn(|| received.try_recv().ok())
            .filter_map(|event| match event { Event::External(url) => Some(url), _ => None }).collect();
        assert_eq!(opened, ["slack://T1/magic-login/abc", "mailto:x@y.z"]);
        drop((publish, session));
        let fetch: Vec<serde_json::Value> = super::super::pipe::written(reader).into_iter()
            .filter(|m| m["method"].as_str().is_some_and(|m| m.starts_with("Fetch."))).map(|m| json!([m["method"], m["params"]])).collect();
        assert_eq!(fetch, [
            json!(["Fetch.failRequest", {"requestId": "R1", "errorReason": "Aborted"}]),
            json!(["Fetch.continueRequest", {"requestId": "R2"}]),
            json!(["Fetch.continueRequest", {"requestId": "R3"}]),
            json!(["Fetch.failRequest", {"requestId": "R4", "errorReason": "Aborted"}]),
        ]);
    }

    /// O texto copiado pela página chega inteiro (acento, quebra de linha, `%`) e não é aberto como endereço de app. Sem o
    /// prefixo sorteado, não vale: qualquer quadro da página pode navegar.
    #[::gpui::test]
    fn text_copied_by_the_page_reaches_the_app_and_is_not_opened(cx: &mut ::gpui::TestAppContext) {
        use std::{cell::{Cell, RefCell}, rc::Rc};
        use crate::browser::Event;
        let (session, _reader) = super::Session::contract_peer("S");
        let (events, received) = async_channel::unbounded();
        let state = Rc::new(RefCell::new(crate::browser::model::PageState::default()));
        let executor = cx.foreground_executor().clone();
        let _publish = super::listen(&session, "MAIN", &state, &events, &executor, &Rc::new(Cell::new(false)), false, None, false, true, &Rc::new(Cell::new(false)));
        let prefix = super::COPY_PREFIX.as_str();
        for url in [format!("{prefix}ol%C3%A1%0A100%25%20certo"), prefix.to_owned(), "hangar-copy:de-outro-quadro".to_owned()] {
            session.contract_event("Page.frameScheduledNavigation", json!({"frameId": "MAIN", "reason": "scriptInitiated", "url": url}));
        }
        let (mut copied, mut opened) = (vec![], vec![]);
        while let Ok(event) = received.try_recv() {
            match event { Event::Copied(text) => copied.push(text), Event::External(url) => opened.push(url), _ => {} }
        }
        assert_eq!(copied, ["olá\n100% certo"]);
        assert!(opened.is_empty(), "{opened:?}");
    }

    /// A página cancela exatamente o que o app manda ao sistema: o script leva a lista do `model`.
    #[test]
    fn the_page_script_keeps_the_same_schemes_the_app_keeps() {
        for marker in ["__KEPT__", "__COPY__", "__SELECTED__"] { assert!(!super::SITE_SCRIPTS.contains(marker), "{marker}"); }
        assert!(super::SITE_SCRIPTS.contains(super::COPY_PREFIX.as_str()));
        assert!(super::SITE_SCRIPTS.contains(&crate::browser::model::BROWSER_SCHEMES.join("|")));
    }

    #[test]
    fn only_a_window_open_with_window_features_is_a_popup() {
        assert!(super::is_popup_window(&json!(["width=500", "height=600", "resizable"])), "login do Vault");
        assert!(!super::is_popup_window(&json!(["menubar", "toolbar", "status", "scrollbars", "resizable"])), "window.open(url) é aba");
        assert!(!super::is_popup_window(&json!(["left=0", "menubar", "toolbar", "status", "scrollbars", "resizable"])));
    }

    fn opened(id: &str, url: &str) -> serde_json::Value {
        json!({"targetInfo": {"targetId": id, "type": "page", "openerId": "MAIN", "url": url, "canAccessOpener": true}})
    }

    /// Aba nova (`window.open` sem features, link `_blank`): vira `Event::NewTab` com o alvo já do app, e a página que
    /// a abriu não navega nem fecha nada. Popup com features de janela segue `Event::Popup`.
    #[test]
    fn a_new_page_without_window_features_becomes_a_tab() {
        use crate::browser::Event;
        let (session, reader) = super::Session::contract_peer("S");
        let (events, received) = async_channel::unbounded();
        let popups = super::Popups::default();
        super::watch_new_pages(&session, "MAIN", &events, Some(&popups));
        // `window.open('/outra')`: nasce em branco e o endereço chega depois.
        session.contract_event("Page.windowOpen", json!({"windowFeatures": ["menubar", "toolbar", "status", "scrollbars", "resizable"]}));
        session.contract_browser_event("Target.targetCreated", opened("ABA", "about:blank"));
        assert!(received.try_recv().is_err(), "sem endereço ainda");
        session.contract_browser_event("Target.targetInfoChanged", opened("ABA", "http://site.test/outra"));
        let tab = match received.try_recv() { Ok(Event::NewTab(tab)) => tab.target, _ => String::from("nenhuma") };
        assert_eq!(tab, "ABA", "window.open sem features vira aba");
        assert!(session.browser().owns("ABA"));
        // Link `_blank`: já nasce com o endereço.
        session.contract_browser_event("Target.targetCreated", opened("LINK", "http://site.test/link"));
        assert!(matches!(received.try_recv(), Ok(Event::NewTab(t)) if t.target == "LINK"));
        // Login em popup continua popup.
        session.contract_event("Page.windowOpen", json!({"windowFeatures": ["width=500", "height=600", "resizable"]}));
        session.contract_browser_event("Target.targetCreated", opened("LOGIN", "about:blank"));
        assert!(matches!(received.try_recv(), Ok(Event::Popup(id)) if id == "LOGIN"));
        drop(session);
        let sent = super::super::pipe::written(reader);
        assert!(!sent.iter().any(|m| m["method"] == "Page.navigate" || m["method"] == "Target.closeTarget"), "{sent:?}");
    }

    /// `window.open()` sem endereço (a página escreve no documento vazio, que nunca navega): vira aba já no nascimento.
    /// Link `_blank` com o endereço de um arquivo continua esperando: se virar download, ele volta à aba que o abriu.
    #[test]
    fn an_empty_window_open_becomes_a_tab_at_once() {
        use crate::browser::Event;
        let (session, _reader) = super::Session::contract_peer("S");
        let (events, received) = async_channel::unbounded();
        let popups = super::Popups::default();
        super::watch_new_pages(&session, "MAIN", &events, Some(&popups));
        let tab = json!(["menubar", "toolbar", "status", "scrollbars", "resizable"]);
        for (id, asked) in [("VAZIA", "about:blank"), ("SEM_URL", "")] {
            session.contract_event("Page.windowOpen", json!({"url": asked, "windowFeatures": tab}));
            session.contract_browser_event("Target.targetCreated", opened(id, "about:blank"));
            assert!(matches!(received.try_recv(), Ok(Event::NewTab(t)) if t.target == id), "{id}");
            assert!(session.browser().owns(id));
        }
        session.contract_event("Page.windowOpen", json!({"url": "https://site.test/nota.pdf", "windowFeatures": tab}));
        session.contract_browser_event("Target.targetCreated", opened("ARQUIVO", "about:blank"));
        assert!(received.try_recv().is_err(), "o link do arquivo espera o endereço");
        assert!(!session.browser().owns("ARQUIVO"));
    }

    /// Sem abas (popup adotado, página da conversa por endereço): o endereço da página nova abre nesta, e ela fecha.
    #[test]
    fn without_tabs_a_new_page_opens_in_the_same_page() {
        let (session, reader) = super::Session::contract_peer("S");
        let (events, received) = async_channel::unbounded();
        super::watch_new_pages(&session, "MAIN", &events, None);
        session.contract_browser_event("Target.targetCreated", opened("NOVA", "http://site.test/outra"));
        assert!(received.try_recv().is_err());
        drop(session);
        let sent = super::super::pipe::written(reader);
        assert!(sent.iter().any(|m| m["method"] == "Page.navigate" && m["params"]["url"] == "http://site.test/outra" && m["sessionId"] == "S"), "{sent:?}");
        assert!(sent.iter().any(|m| m["method"] == "Target.closeTarget" && m["params"]["targetId"] == "NOVA"), "{sent:?}");
    }

    #[test]
    fn zoom_keeps_frame_pixels_and_divides_the_css_viewport() {
        assert_eq!(super::zoomed_metrics(1000., 600., 2., 1.), (1000, 600, 2.));
        assert_eq!(super::zoomed_metrics(1000., 600., 2., 2.), (500, 300, 4.));
        assert_eq!(super::zoomed_metrics(1000., 600., 2., 0.5), (2000, 1200, 1.));
        assert_eq!(super::zoomed_metrics(1000., 600., 2., 0.), (1000, 600, 2.), "zoom inválido vale 1");
    }

    #[test]
    fn fit_apply_stops_screencast_before_restarting_on_resize() {
        let (session, reader) = super::Session::contract_peer("S");
        let fit = super::Fit { session: session.clone(), window: 7, decoration: 0., w: 1896., h: 880., frame_scale: 1., zoom: 1. };
        fit.apply(true);
        fit.apply(false);
        session.viewport.held.set(true);
        fit.apply(true);
        drop((fit, session));
        let methods: Vec<String> = super::super::pipe::written(reader).into_iter()
            .filter(|m| m["sessionId"] == "S")
            .map(|m| m["method"].as_str().unwrap_or("").to_owned())
            .collect();
        assert_eq!(methods, [
            "Emulation.setDeviceMetricsOverride",
            "Page.stopScreencast",
            "Page.startScreencast",
            "Page.startScreencast",
            "Page.stopScreencast",
            "Page.startScreencast",
        ]);
    }

    #[test]
    fn frame_matches_target_rejects_downscaled_texture_even_when_metadata_matches() {
        assert!(!super::frame_matches_target(None, (1896, 880), 1., (1896, 880)));
        assert!(!super::frame_matches_target(Some(((1896., 880.), (900, 418))), (1896, 880), 1., (1896, 880)));
        assert!(super::frame_matches_target(Some(((1896., 880.), (1896, 880))), (1896, 880), 1., (1896, 880)));
        // Painel em monitor 1,25×: processo em 1× entrega 1200×800 mesmo com teto 1500×1000.
        assert!(super::frame_matches_target(Some(((1200., 800.), (1200, 800))), (1200, 800), 1., (1500, 1000)));
        // Página em 1,25× com zoom 1,5×.
        assert!(super::frame_matches_target(Some(((800., 533.6), (1000, 667))), (800, 533), 1.25, (1500, 1000)));
        // Zoom out 0,5× limitado pelo teto do screencast.
        assert!(super::frame_matches_target(Some(((2000., 1200.), (1000, 600))), (2000, 1200), 1., (1000, 600)));
    }

    /// Prova de ponta a ponta com o Chromium da máquina e a GPUI sem janela, num perfil e num HOME descartáveis:
    /// processo morto (SIGSEGV) e processo doente (sem zygote, toda página nova cai ao nascer) são trocados pela
    /// abertura seguinte, e aberturas simultâneas sobem um processo só.
    #[test]
    #[ignore = "sobe o Chromium da máquina"]
    fn a_dead_or_sick_chromium_is_replaced_by_the_next_open() {
        use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};
        super::launch::find().unwrap();
        let home = std::env::temp_dir().join(format!("hangar-relaunch-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: antes de qualquer outra thread; o Chromium já foi achado com o HOME de verdade.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", home.join("config")); std::env::set_var("HOME", &home); }
        let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::default();
        let out = outcome.clone();
        gpui_kit::platform::headless().run(move |cx| {
            let (executor, background) = (cx.foreground_executor().clone(), cx.background_executor().clone());
            let starter = move || super::Starter { executor: executor.clone(), background: background.clone(), scale: 1.0 };
            cx.spawn(async move |cx| {
                *out.borrow_mut() = Some(scenario(starter).await);
                let _ = cx.update(|cx| cx.quit());
            }).detach();
        });
        let native_log = std::fs::read_to_string(home.join(".hangar/logs/privado/native.log")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&home);
        outcome.take().expect("o cenario nao terminou").unwrap();
        // A queda vai ao diário com o sinal e o fim do chromium.log; o fim do doente vai como descarte, não queda. Sem
        // zygote o doente às vezes aborta sozinho antes do descarte, e aí o fim dele é queda de verdade.
        let (exits, retired) = (native_log.matches("chromium_exited").count(), native_log.matches("Chromium descartado").count());
        assert_eq!((exits + retired, retired <= 1), (2, true), "{native_log}");
        assert!(native_log.contains("(sinal 11); fim do chromium.log:") && native_log.contains("Received signal 11"), "{native_log}");

        async fn scenario(starter: impl Fn() -> super::Starter) -> Result<(), String> {
            let check = |ok: bool, what: String| if ok { Ok(()) } else { Err(what) };
            let pid = |e: &super::Engine| e.session.browser().pid().unwrap_or(0);
            let (events, _kept) = async_channel::unbounded();
            let first = starter().start(events.clone()).await?;
            let old = pid(&first);
            let hanging = first.cdp().call("Runtime.evaluate", json!({"expression": "new Promise(() => {})", "awaitPromise": true}));
            // SAFETY: o Chromium que este teste subiu.
            unsafe { libc::kill(old as i32, libc::SIGSEGV); }
            let crashed = Instant::now();
            let failed = hanging.await.err().ok_or("a chamada pendente nao falhou")?;
            check(failed.contains("chromium_exited") && failed.contains("sinal 11"), format!("erro da chamada pendente: {failed}"))?;
            check(crashed.elapsed() < Duration::from_secs(5), format!("pendente falhou em {:?}", crashed.elapsed()))?;
            check(!first.alive(), "o motor do Chromium morto segue vivo".into())?;
            let (a, b) = futures::join!(starter().start(events.clone()), starter().start(events.clone()));
            let (a, b) = (a?, b?);
            eprintln!("refeito {:?} depois da queda", crashed.elapsed());
            check(crashed.elapsed() < Duration::from_secs(10), format!("refeito em {:?}", crashed.elapsed()))?;
            check(pid(&a) == pid(&b) && pid(&a) != old, format!("aberturas simultaneas: {} e {} (antigo {old})", pid(&a), pid(&b)))?;
            // Doente: sem zygote o processo segue de pé, mas toda página nova cai ao nascer.
            let sick = pid(&a);
            for entry in std::fs::read_dir("/proc").map_err(|e| e.to_string())?.flatten() {
                let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
                let parent = stat.rsplit(')').next().and_then(|r| r.split_whitespace().nth(1)).and_then(|p| p.parse::<u32>().ok());
                let cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
                if parent == Some(sick) && cmdline.windows(13).any(|w| w == b"--type=zygote")
                    && let Some(zygote) = entry.file_name().to_str().and_then(|p| p.parse::<i32>().ok()) {
                    // SAFETY: filho do Chromium que este teste subiu.
                    unsafe { libc::kill(zygote, libc::SIGKILL); }
                }
            }
            let asked = Instant::now();
            let c = starter().start(events.clone()).await?;
            eprintln!("doente trocado em {:?}", asked.elapsed());
            check(pid(&c) != sick && c.alive(), format!("abertura no Chromium doente: pid {} (doente {sick})", pid(&c)))?;
            check(asked.elapsed() < Duration::from_secs(10), format!("troca do doente em {:?}", asked.elapsed()))?;
            check(!a.alive() && !b.alive(), "motores do Chromium descartado seguem vivos".into())?;
            Ok(())
        }
    }

    /// Duas sessões no mesmo Chromium: a página que a segunda abre não é popup de ninguém, e a primeira não a fecha (o
    /// que derrubava a abertura, descartava o processo e levava junto a página da primeira).
    #[test]
    #[ignore = "sobe o Chromium da máquina"]
    fn a_second_session_opens_beside_the_first_in_the_same_chromium() {
        use std::{cell::RefCell, rc::Rc, time::Duration};
        super::launch::find().unwrap();
        let home = std::env::temp_dir().join(format!("hangar-second-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: antes de qualquer outra thread; o Chromium já foi achado com o HOME de verdade.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", home.join("config")); std::env::set_var("HOME", &home); }
        let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::default();
        let out = outcome.clone();
        gpui_kit::platform::headless().run(move |cx| {
            let (executor, background) = (cx.foreground_executor().clone(), cx.background_executor().clone());
            let starter = move || super::Starter { executor: executor.clone(), background: background.clone(), scale: 1.0 };
            cx.spawn(async move |cx| {
                *out.borrow_mut() = Some(scenario(starter).await);
                let _ = cx.update(|cx| cx.quit());
            }).detach();
        });
        let _ = std::fs::remove_dir_all(&home);
        outcome.take().expect("o cenario nao terminou").unwrap();

        async fn scenario(starter: impl Fn() -> super::Starter) -> Result<(), String> {
            let pid = |e: &super::Engine| e.session.browser().pid().unwrap_or(0);
            let (events, _kept) = async_channel::unbounded();
            let first = starter().start(events.clone()).await?;
            let old = pid(&first);
            for round in 0..3 {
                let second = starter().start(events.clone()).await?;
                // O fechamento indevido chega depois da resposta: dá tempo dele aparecer.
                starter().background.timer(Duration::from_millis(500)).await;
                if !(first.alive() && second.alive() && pid(&second) == old) {
                    return Err(format!("rodada {round}: primeira viva {}, segunda viva {}, pid {} (antes {old})",
                        first.alive(), second.alive(), pid(&second)));
                }
            }
            // Popup `noopener` de página do app segue fechando: ele traz o opener, que o filtro acima exige.
            let browser = first.session.browser();
            let (born, gone): (Rc<RefCell<Vec<(String, String)>>>, Rc<RefCell<Vec<String>>>) = (Rc::default(), Rc::default());
            let b = born.clone();
            browser.watch("teste", "Target.targetCreated", move |p| b.borrow_mut().push((
                p["targetInfo"]["targetId"].as_str().unwrap_or("").into(), p["targetInfo"]["openerId"].as_str().unwrap_or("").into())));
            let g = gone.clone();
            browser.watch("teste", "Target.targetDestroyed", move |p| g.borrow_mut().push(p["targetId"].as_str().unwrap_or("").into()));
            first.cdp().call("Runtime.evaluate", json!({"expression": "window.open('http://127.0.0.1:9/', '_blank', 'noopener')", "userGesture": true})).await?;
            starter().background.timer(Duration::from_secs(2)).await;
            let popup = born.borrow().iter().find(|(id, _)| *id != first.target).cloned().ok_or("o popup nao nasceu")?;
            if popup.1 != first.target || !gone.borrow().contains(&popup.0) {
                return Err(format!("popup {popup:?} (opener esperado {}), fechados {:?}", first.target, gone.borrow()));
            }
            Ok(())
        }
    }

    /// Login por popup (o OIDC do Vault): `window.open` com features de janela vira alvo próprio, adotado com o opener
    /// intacto; o `postMessage` dele chega à origem e o `window.close()` avisa o painel. `window.open` sem features e
    /// link `_blank` viram aba nova, e a origem fica onde estava.
    #[test]
    #[ignore = "sobe o Chromium da máquina"]
    fn a_login_popup_keeps_its_opener_and_its_close_returns_to_the_origin() {
        use std::{cell::RefCell, io::{Read, Write}, net::TcpListener, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};
        super::launch::find().unwrap();
        let home = std::env::temp_dir().join(format!("hangar-popup-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: antes de qualquer outra thread; o Chromium já foi achado com o HOME de verdade.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", home.join("config")); std::env::set_var("HOME", &home); }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let stop = Arc::new(AtomicBool::new(false));
        let popup_uas = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let server = {
            let (stop, popup_uas) = (stop.clone(), popup_uas.clone());
            std::thread::spawn(move || for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) { break; }
                let Ok(mut stream) = stream else { continue };
                let mut request = [0u8; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                let raw = String::from_utf8_lossy(&request[..n]);
                let path = raw.split_whitespace().nth(1).unwrap_or("/").to_owned();
                if path == "/popup" || path == "/sozinho" {
                    let ua = raw.lines()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.trim().to_owned()))
                        .unwrap_or_default();
                    popup_uas.lock().unwrap().push(ua);
                }
                let body = match path.as_str() {
                    "/" => "<title>origem</title><script>addEventListener('message', e => document.title = 'got:' + e.data)</script>",
                    "/popup" => "<title>login</title><p>login</p>",
                    "/sozinho" => "<script>opener.postMessage('sozinho', '*'); close()</script>",
                    _ => "<title>outra</title>",
                };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            })
        };
        let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::default();
        let out = outcome.clone();
        gpui_kit::platform::headless().run(move |cx| {
            let (executor, background) = (cx.foreground_executor().clone(), cx.background_executor().clone());
            let starter = move || super::Starter { executor: executor.clone(), background: background.clone(), scale: 1.0 };
            cx.spawn(async move |cx| {
                *out.borrow_mut() = Some(scenario(starter, base).await);
                let _ = cx.update(|cx| cx.quit());
            }).detach();
        });
        // A conexão acorda o `accept`, que vê o pedido de parada.
        stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(addr);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&home);
        outcome.take().expect("o cenario nao terminou").unwrap();
        let seen = popup_uas.lock().unwrap();
        assert!(!seen.is_empty(), "nenhum request de popup foi capturado");
        for ua in seen.iter() {
            assert!(!ua.contains("HeadlessChrome"), "popup saiu como HeadlessChrome: {ua}");
            assert!(ua.contains(&format!("Hangar/{}", env!("CARGO_PKG_VERSION"))), "popup sem token Hangar: {ua}");
        }

        async fn scenario(starter: impl Fn() -> super::Starter, base: String) -> Result<(), String> {
            let background = starter().background;
            let eval = async |engine: &super::Engine, expression: &str| -> Result<serde_json::Value, String> {
                let r = engine.cdp().call("Runtime.evaluate", json!({"expression": expression, "returnByValue": true, "userGesture": true})).await?;
                Ok(r["result"]["value"].clone())
            };
            // Espera por condição, com teto que só estoura se a página travar.
            let until = async |engine: &super::Engine, expression: &str, want: serde_json::Value| -> Result<(), String> {
                for _ in 0..100 {
                    if eval(engine, expression).await.ok() == Some(want.clone()) { return Ok(()); }
                    background.timer(Duration::from_millis(100)).await;
                }
                Err(format!("{expression} nunca deu {want}: {:?}", eval(engine, expression).await))
            };
            let next = async |received: &async_channel::Receiver<super::Event>, popup: bool| -> Option<super::Event> {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while std::time::Instant::now() < deadline {
                    match received.try_recv() {
                        Ok(e @ super::Event::Popup(_)) if popup => return Some(e),
                        Ok(e @ super::Event::Closed) if !popup => return Some(e),
                        Ok(_) => {}
                        Err(_) => background.timer(Duration::from_millis(50)).await,
                    }
                }
                None
            };
            let (events, received) = async_channel::unbounded();
            let origin = starter().start(events).await?;
            origin.load(&format!("{base}/"));
            until(&origin, "document.title", json!("origem")).await?;
            eval(&origin, "window.open('/popup', 'login', 'width=500,height=600'), 0").await?;
            let Some(super::Event::Popup(target)) = next(&received, true).await else { return Err("o popup nao foi anunciado".into()) };
            let (popup_events, popup_received) = async_channel::unbounded();
            let popup = origin.adopt(target, popup_events).await?;
            let shown = popup.page().url.unwrap_or_default();
            if !shown.ends_with("/popup") { return Err(format!("barra do popup sem o endereço dele: {shown:?}")); }
            until(&popup, "location.pathname + ' ' + !!window.opener", json!("/popup true")).await?;
            until(&origin, "location.pathname", json!("/")).await?;
            eval(&popup, "window.opener.postMessage('ok', '*'); window.close(); 0").await?;
            next(&popup_received, false).await.ok_or("o fechamento do popup nao chegou")?;
            drop(popup);
            until(&origin, "document.title + ' ' + location.pathname", json!("got:ok /")).await?;
            // Login já autorizado: o popup responde e fecha antes ou durante a adoção, e isso não é falha.
            eval(&origin, "window.open('/sozinho', 'login', 'width=500,height=600'), 0").await?;
            let Some(super::Event::Popup(target)) = next(&received, true).await else { return Err("o segundo popup nao foi anunciado".into()) };
            let (popup_events, popup_received) = async_channel::unbounded();
            match origin.adopt(target, popup_events).await {
                Ok(popup) => { next(&popup_received, false).await.ok_or("o popup que fechou sozinho nao avisou")?; drop(popup); }
                Err(e) if e.starts_with(super::POPUP_GONE) => {}
                Err(e) => return Err(format!("popup que fechou sozinho virou falha: {e}")),
            }
            until(&origin, "document.title", json!("got:sozinho")).await?;
            // "Fechar janela": o painel larga o popup, e a origem não abre o endereço dele no lugar.
            eval(&origin, "window.open('/popup', 'login', 'width=500,height=600'), 0").await?;
            let Some(super::Event::Popup(target)) = next(&received, true).await else { return Err("o terceiro popup nao foi anunciado".into()) };
            let (popup_events, _popup_received) = async_channel::unbounded();
            drop(origin.adopt(target, popup_events).await?);
            background.timer(Duration::from_secs(1)).await;
            let at = eval(&origin, "location.pathname").await?;
            if at != json!("/") { return Err(format!("fechar o popup levou a origem para {at}")); }
            // Sem features de janela é aba: `Event::NewTab`, e a origem fica onde estava. Link `target=_blank` idem.
            let tab_of = async |received: &async_channel::Receiver<super::Event>| -> Option<String> {
                let wait = async { loop {
                    match received.recv().await {
                        Ok(super::Event::NewTab(tab)) => return Some(tab.target),
                        Ok(super::Event::Popup(_)) | Err(_) => return None,
                        Ok(_) => {}
                    }
                } };
                match futures::future::select(std::pin::pin!(wait), std::pin::pin!(background.timer(Duration::from_secs(10)))).await {
                    futures::future::Either::Left((tab, _)) => tab,
                    futures::future::Either::Right(_) => None,
                }
            };
            let link = "const a = document.createElement('a'); a.href = '/link'; a.target = '_blank'; document.body.append(a); a.click(), 0";
            for (open, path) in [("window.open('/outra'), 0", "/outra"), (link, "/link")] {
                eval(&origin, open).await?;
                let target = tab_of(&received).await.ok_or_else(|| format!("{open} nao virou aba"))?;
                let (tab_events, _tab_received) = async_channel::unbounded();
                let tab = origin.adopt_tab(target, tab_events, crate::browser::DownloadSink::new(Rc::default(), async_channel::unbounded().0)).await?;
                until(&tab, "location.pathname", json!(path)).await?;
                drop(tab);
            }
            until(&origin, "location.pathname", json!("/")).await?;
            // Página descartada com um popup anunciado que ninguém adotou: ele fecha junto, sem ficar rodando sem dono.
            eval(&origin, "window.open('/popup', 'login', 'width=500,height=600'), 0").await?;
            let Some(super::Event::Popup(target)) = next(&received, true).await else { return Err("o quarto popup nao foi anunciado".into()) };
            let browser = origin.session.browser().clone();
            drop(origin);
            for _ in 0..50 {
                if browser.call(None, "Target.getTargetInfo", json!({"targetId": target})).await.is_err() { return Ok(()); }
                background.timer(Duration::from_millis(100)).await;
            }
            Err("popup nao adotado sobreviveu a pagina que o abriu".into())
        }
    }

    /// Pool compartilhado: várias superfícies dividem as threads do pool, cada uma descarta quadros antigos no slot
    /// único, segura o próximo decode até `seen()` (backpressure com ack), encolhe os buffers ao esconder e libera
    /// `Arc<Surface>` no `close()`.
    #[test]
    fn shared_frame_pool_serves_multiple_surfaces_with_single_slot_backpressure_and_clean_close() {
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        let (pool, handles) = super::FramePool::spawn(2);
        let decoded: Arc<Mutex<Vec<(&'static str, String)>>> = Arc::default();
        let make = |name: &'static str| {
            let acks: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
            let ack_out = acks.clone();
            let (events, received) = async_channel::unbounded();
            let mut s = super::Surface {
                shown: Mutex::new(None),
                slot: Mutex::default(),
                replaced: std::sync::atomic::AtomicBool::new(false),
                card: std::sync::atomic::AtomicBool::new(false),
                events,
                ack: Box::new(move |id| ack_out.lock().unwrap().push(id)),
                pool: pool.clone(),
                test_upload: None,
            };
            let decoded_out = decoded.clone();
            s.test_upload = Some(Arc::new(move |data, bytes, pixels| {
                bytes.clear();
                bytes.extend_from_slice(data.as_bytes());
                pixels.resize(4096, 7);
                decoded_out.lock().unwrap().push((name, data.to_owned()));
                Ok(())
            }));
            (Arc::new(s), received, acks)
        };

        let (a, rx_a, acks_a) = make("a");
        let (b, rx_b, acks_b) = make("b");
        a.frame(json!({"sessionId": 1, "data": "a1"}));
        b.frame(json!({"sessionId": 10, "data": "b1"}));
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        let wait_event = |rx: &async_channel::Receiver<crate::browser::Event>| {
            rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), rx.recv()).await })
                .expect("timeout esperando Event::Frame")
                .expect("canal de eventos fechou")
        };
        assert!(matches!(wait_event(&rx_a), crate::browser::Event::Frame));
        assert!(matches!(wait_event(&rx_b), crate::browser::Event::Frame));
        assert!(acks_a.lock().unwrap().is_empty(), "backpressure: só confirma depois de seen()");
        assert!(acks_b.lock().unwrap().is_empty());

        // Enquanto `a` não desenhou (`unseen = true`), a2 é sobrescrito por a3 no slot único sem decodificar a2.
        a.frame(json!({"sessionId": 2, "data": "a2"}));
        a.frame(json!({"sessionId": 3, "data": "a3"}));
        a.seen();
        assert_eq!(*acks_a.lock().unwrap(), [json!(1), json!(2)], "seen() confirma o desenhado e o substituído");
        assert!(matches!(wait_event(&rx_a), crate::browser::Event::Frame));
        let a_frames: Vec<String> = decoded.lock().unwrap().iter().filter(|(n, _)| *n == "a").map(|(_, d)| d.clone()).collect();
        assert_eq!(a_frames, ["a1", "a3"], "a2 foi descartado antes do decode");

        // Textura da placa: a página a retoma logo, então é copiada na chegada. Só espera a tela quem chega com ela atrasada.
        let (c, rx_c, acks_c) = make("c");
        c.frame(json!({"sessionId": 20, "shared": {"fd": 1}}));
        assert!(matches!(wait_event(&rx_c), crate::browser::Event::Frame));
        assert_eq!(*acks_c.lock().unwrap(), [json!(20)], "com a tela em dia, confirma sem esperar o desenho");
        c.frame(json!({"sessionId": 21, "shared": {"fd": 2}}));
        assert!(matches!(wait_event(&rx_c), crate::browser::Event::Frame));
        assert_eq!(*acks_c.lock().unwrap(), [json!(20)], "copiada, mas a tela ainda deve o quadro anterior");
        c.seen();
        assert_eq!(*acks_c.lock().unwrap(), [json!(20), json!(21)]);
        c.close();
        drop(c);

        // `hide()` confirma pendentes e dispara o encolhimento nos workers ociosos (verificado após `shutdown`).
        let before_shrink = super::lock(&pool.state).shrinks_done;
        a.hide();
        b.hide();
        assert_eq!(*acks_a.lock().unwrap(), [json!(1), json!(2), json!(3)]);
        assert_eq!(*acks_b.lock().unwrap(), [json!(10)]);

        // `close()` e drop não retêm `Arc<Surface>` no pool; o `shutdown` garante que os workers drenaram e encolheram.
        let weak_a = Arc::downgrade(&a);
        let weak_b = Arc::downgrade(&b);
        a.close();
        b.close();
        drop((a, b));
        pool.shutdown(handles);
        assert!(super::lock(&pool.state).shrinks_done > before_shrink, "workers devem encolher buffers após hide()/close()");
        assert!(weak_a.upgrade().is_none() && weak_b.upgrade().is_none(), "pool não deve reter Surface após close()");
    }

    /// Descanso de aba oculta no Linux: `sleep()` solta foco e congela; `wake()` acorda na ordem certa, unifica
    /// esperas concorrentes e `load()` só manda `Page.navigate` depois da confirmação de `active`.
    #[::gpui::test]
    fn sleep_freezes_hidden_engine_and_load_waits_for_wake_before_navigating(cx: &mut ::gpui::TestAppContext) {
        use std::{cell::{Cell, RefCell}, rc::Rc};

        let (session, reader) = super::Session::contract_peer("S");
        let (events, _received) = async_channel::unbounded();
        let (pool, handles) = super::FramePool::spawn(1);
        let surface = super::Surface::in_pool(events, Box::new(|_| {}), pool.clone());
        let engine = super::Engine {
            session: session.clone(),
            publish: Rc::new(|_| {}),
            state: Rc::new(RefCell::new(crate::browser::model::PageState::default())),
            target: "MAIN".into(),
            window: 1,
            decoration: 0.,
            executor: cx.foreground_executor().clone(),
            background: cx.background_executor.clone(),
            surface,
            placed: Cell::new(None),
            bounds_pending: Rc::default(),
            last_resize: Cell::new(None),
            pending_move: Rc::default(),
            move_scheduled: Rc::default(),
            resizes: Rc::default(),
            visible: Rc::new(Cell::new(false)),
            pressed: Cell::new(false),
            dead: Rc::new(Cell::new(false)),
            asleep: Rc::new(Cell::new(false)),
            sleep_gen: Rc::new(Cell::new(0)),
            waking: Rc::default(),
            nav_gen: Rc::new(Cell::new(0)),
            page_scale: None,
            zoom: Cell::new(1.),
            slice: Default::default(),
            announced: super::Popups::default(),
            context: super::Context::Profile,
            exceptions: Rc::new(Cell::new(0)),
            downloads: None,
        };

        engine.sleep();
        assert!(engine.is_asleep());
        // `load()` numa aba dormindo acorda primeiro e NÃO manda `Page.navigate` antes da confirmação de `active`.
        // Um segundo `load()` antes da conclusão cancela o anterior (`nav_gen`), evitando inversão de ordem.
        engine.load("https://site.test/antigo");
        engine.load("https://site.test/novo");
        let second_wake = engine.wake();
        let woke = Rc::new(Cell::new(false));
        let woke_flag = woke.clone();
        cx.foreground_executor().spawn(async move { second_wake.await; woke_flag.set(true); }).detach();
        cx.run_until_parked();
        assert!(!woke.get(), "wake só termina depois das respostas do Chromium");

        // Respostas: Emulation.setFocusEmulationEnabled(false), Page.setWebLifecycleState(frozen),
        // Page.setWebLifecycleState(active), Emulation.setFocusEmulationEnabled(true).
        for _ in 0..4 { session.contract_answer(json!({})); }
        cx.run_until_parked();
        assert!(woke.get());
        assert!(!engine.is_asleep());
        // Agora `Page.navigate` saiu; responde para encerrar `finish_load`.
        session.contract_answer(json!({}));
        cx.run_until_parked();

        drop((engine, session));
        pool.shutdown(handles);
        let sent: Vec<(String, serde_json::Value)> = super::super::pipe::written(reader).into_iter()
            .filter(|m| m["sessionId"] == "S")
            .map(|m| (m["method"].as_str().unwrap_or("").to_owned(), m["params"].clone()))
            .collect();
        assert_eq!(sent, [
            ("Emulation.setFocusEmulationEnabled".into(), json!({"enabled": false})),
            ("Page.setWebLifecycleState".into(), json!({"state": "frozen"})),
            ("Page.setWebLifecycleState".into(), json!({"state": "active"})),
            ("Emulation.setFocusEmulationEnabled".into(), json!({"enabled": true})),
            ("Page.navigate".into(), json!({"url": "https://site.test/novo"})),
        ]);
    }

    /// Prova de ponta a ponta no Chromium real (`chrome-headless-shell` ou `HANGAR_CHROMIUM`):
    /// `snapshot` desliga `Accessibility` e preserva `@eN`/`click`, `sleep()` congela timers JS, `wake().await`
    /// devolve navegação/`click`/`snapshot`/`shot`, e múltiplos `Engine`s compartilham no máximo `FRAME_WORKERS`
    /// threads `chromium-frames-*`.
    #[test]
    #[ignore = "sobe o Chromium da máquina"]
    fn hidden_tab_sleep_wake_accessibility_and_shared_pool_work_in_real_chromium() {
        use std::{cell::RefCell, io::{Read, Write}, net::{TcpListener, TcpStream}, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};
        use crate::browser::control::{CdpPage, Controller, EVENTS, Reply};

        super::launch::find().unwrap();
        let home = std::env::temp_dir().join(format!("hangar-struct-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: antes de subir o Chromium; o binário já foi resolvido com o HOME real.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", home.join("config")); std::env::set_var("HOME", &home); }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let stop = Arc::new(AtomicBool::new(false));
        let server = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while let Ok((mut stream, _)) = listener.accept() {
                    if stop.load(Ordering::Relaxed) { break; }
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut req = [0u8; 1024];
                    let n = stream.read(&mut req).unwrap_or(0);
                    let path = std::str::from_utf8(&req[..n]).unwrap_or("").split_whitespace().nth(1).unwrap_or("/");
                    let body = format!(
                        "<!doctype html><html><head><title>Page {path}</title></head><body>\
                        <button id='btn' onclick='window.__clicks=(window.__clicks||0)+1'>Acao {path}</button>\
                        <input id='inp' type='text' placeholder='Nome'>\
                        <script>window.__ticks=0;setInterval(()=>{{window.__ticks++;}},40);</script></body></html>"
                    );
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                }
            })
        };

        let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::default();
        let out = outcome.clone();
        gpui_kit::platform::headless().run(move |cx| {
            let (executor, background) = (cx.foreground_executor().clone(), cx.background_executor().clone());
            let starter = move || super::Starter { executor: executor.clone(), background: background.clone(), scale: 1.0 };
            cx.spawn(async move |cx| {
                *out.borrow_mut() = Some(scenario(starter, base).await);
                let _ = cx.update(|cx| cx.quit());
            }).detach();
        });
        stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(addr);
        let _ = server.join();
        let _ = std::fs::remove_dir_all(&home);
        outcome.take().expect("o cenario nao terminou").unwrap();

        async fn scenario(starter: impl Fn() -> super::Starter, base: String) -> Result<(), String> {
            let background = starter().background;
            let (events, _rx) = async_channel::unbounded();
            // Abre 4 Engines para provar que o pool não cria 1 thread por Engine.
            let mut engines = Vec::new();
            for _ in 0..4 { engines.push(starter().start(events.clone()).await?); }
            let frame_threads = std::fs::read_dir("/proc/self/task").map_err(|e| e.to_string())?.flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
                .filter(|c| c.trim().starts_with("chromium-frames"))
                .count();
            if frame_threads == 0 || frame_threads > super::FRAME_WORKERS {
                return Err(format!("esperava 1..={} threads chromium-frames, achou {frame_threads}", super::FRAME_WORKERS));
            }

            let engine = &engines[0];
            let cdp = engine.cdp();
            let ctl = Rc::new(Controller::new(CdpPage { cdp: cdp.clone(), executor: background.clone() }, true));
            for event in EVENTS {
                let weak = Rc::downgrade(&ctl);
                let _ = cdp.on(event, move |p| if let Some(c) = weak.upgrade() { c.on_event(event, &p); });
            }
            ctl.start().await;

            let text = |r: Reply| match r { Reply::Text(t) => Ok(t), Reply::Error(_, e) => Err(e), Reply::Png(_) => Err("png inesperado".into()) };
            let url1 = format!("{base}/um");
            text(ctl.run("goto", &[url1]).await)?;
            let snap1 = text(ctl.run("snapshot", &[]).await)?;
            if !snap1.contains("Acao /um") || !snap1.contains("@e1") { return Err(format!("snapshot 1 inesperado: {snap1}")); }
            let click1 = text(ctl.run("click", &["@e1".into()]).await)?;
            if !click1.starts_with("ok:") { return Err(format!("click 1 falhou: {click1}")); }
            let fill1 = text(ctl.run("fill", &["@e2".into(), "Hangar".into()]).await)?;
            if !fill1.starts_with("ok:") { return Err(format!("fill 1 falhou: {fill1}")); }

            // Dorme e verifica que os timers JS realmente congelaram.
            let before = cdp.call("Runtime.evaluate", json!({"expression": "window.__ticks", "returnByValue": true})).await?["result"]["value"].as_i64().unwrap_or(0);
            engine.sleep();
            background.timer(Duration::from_millis(600)).await;
            // Acorda e espera `active` antes de consultar/navegar/clicar.
            engine.wake().await;
            let right_after = cdp.call("Runtime.evaluate", json!({"expression": "window.__ticks", "returnByValue": true})).await?["result"]["value"].as_i64().unwrap_or(0);
            if right_after - before > 3 {
                return Err(format!("timers não congelaram durante sleep: antes={before}, logo depois={right_after}"));
            }
            background.timer(Duration::from_millis(300)).await;
            let awake = cdp.call("Runtime.evaluate", json!({"expression": "window.__ticks", "returnByValue": true})).await?["result"]["value"].as_i64().unwrap_or(0);
            if awake <= right_after {
                return Err(format!("timers não voltaram após wake: logo depois={right_after}, depois={awake}"));
            }

            // Navegação, snapshot, click e shot após acordar.
            let url2 = format!("{base}/dois");
            text(ctl.run("goto", &[url2]).await)?;
            let snap2 = text(ctl.run("snapshot", &[]).await)?;
            if !snap2.contains("Acao /dois") { return Err(format!("snapshot 2 inesperado: {snap2}")); }
            let click2 = text(ctl.run("click", &["@e1".into()]).await)?;
            if !click2.starts_with("ok:") { return Err(format!("click 2 após wake falhou: {click2}")); }
            match ctl.run("shot", &[]).await {
                Reply::Png(bytes) if bytes.len() > 100 => {}
                other => return Err(format!("shot após wake falhou: {}", matches!(other, Reply::Png(_)))),
            }
            Ok(())
        }
    }
}
