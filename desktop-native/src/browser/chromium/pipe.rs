//! Um Chromium por processo do app, compartilhado pelos navegadores das sessões, e as sessões CDP sobre o pipe dele.
//! Respostas voltam direto da thread de leitura; eventos são entregues na thread da interface, como no WebView2.
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::Future,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Child,
    rc::{Rc, Weak},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::{StreamExt, future::{Either, FutureExt, LocalBoxFuture, Shared, select}};
use gpui_kit::{BackgroundExecutor, ForegroundExecutor, Task};
use serde_json::{Value, json};

use super::launch;
use crate::browser::{downloads, model};

type Reply = Result<Value, String>;
type Handler = Rc<RefCell<dyn FnMut(Value)>>;
type Done = Box<dyn FnOnce(Reply) + Send>;
/// Consome um evento na própria thread de leitura (o quadro do painel, entregue sem passar pela interface).
pub type Sink = Box<dyn Fn(Value) + Send>;
/// Confirma ao Chromium o quadro de screencast com este número, de qualquer thread.
pub type Acker = Box<dyn Fn(Value) + Send + Sync>;
type Ready = Shared<LocalBoxFuture<'static, Result<(), String>>>;
const LAUNCH_WAIT: Duration = Duration::from_secs(10);
const SHOT: &str = "Page.captureScreenshot";
/// Espera antes de reenviar o primeiro print sem resposta; dobra a cada reenvio, até `SHOT_RESENDS`.
const SHOT_RESEND: Duration = Duration::from_millis(250);
const SHOT_RESENDS: u32 = 5;

/// O lado que qualquer thread usa: escrever e casar respostas.
struct Wire {
    /// Só no Ardia: relógio do reenvio do print (`request`).
    resend: Option<BackgroundExecutor>,
    writer: Mutex<std::io::PipeWriter>,
    next: AtomicU64,
    /// id → (sessão, quem espera).
    pending: Mutex<HashMap<u64, (Option<String>, Done)>>,
    /// Sessões cuja página caiu: o Chromium aceita o comando e nunca responde, então ele falha já.
    /// ponytail: só cresce; uma entrada por página caída.
    fallen: Mutex<HashSet<String>>,
    /// Quadro de screencast por sessão, tratado antes de chegar à interface.
    sinks: Mutex<HashMap<String, Sink>>,
    /// Clientes CDP de fora (`/cdp/browser`): cada um recebe os eventos das sessões dele, e só deles.
    taps: Mutex<HashMap<u64, Tapped>>,
    /// O processo; quem o fecha (o `Drop`, o `retire`) ou a thread de leitura, quando ele sai sozinho, o recolhe.
    child: Mutex<Option<Child>>,
    /// Por que este Chromium não serve mais. Gravado pela thread de leitura assim que o pipe fecha (sem esperar a
    /// interface): quem chama depois recebe isto na hora, e o próximo pedido sobe outro processo.
    gone: OnceLock<String>,
    /// O app pediu o fim (fechar, refazer): a saída não é queda e não vai ao diário.
    asked: AtomicBool,
}

struct Tapped {
    /// Sessões que o cliente abriu e as filhas delas (iframe, worker), que o auto-attach dele traz.
    scope: HashSet<String>,
    out: async_channel::Sender<String>,
}

impl Wire {
    fn new(writer: std::io::PipeWriter, child: Option<Child>, resend: Option<BackgroundExecutor>) -> Arc<Wire> {
        Arc::new(Wire { resend, writer: Mutex::new(writer), next: AtomicU64::new(1), pending: Mutex::default(), fallen: Mutex::default(), sinks: Mutex::default(),
            taps: Mutex::default(), child: Mutex::new(child), gone: OnceLock::new(), asked: AtomicBool::new(false) })
    }

    fn alive(&self) -> bool { self.gone.get().is_none() }

    /// Marca o fim pedido pelo app; `false` quando o processo já tinha saído sozinho, e aí a queda segue ao diário.
    fn retire(&self, reason: &str) -> bool {
        if self.gone.set(format!("{RETIRED}: {reason}")).is_err() { return false; }
        self.asked.store(true, Ordering::SeqCst);
        true
    }

    fn send(&self, session: Option<&str>, method: &str, params: Value, done: Option<Done>) -> Option<u64> {
        // Processo que já saiu: a escrita poderia até passar (pipe ainda aberto por um instante) e ninguém responderia.
        if let Some(gone) = self.gone.get() {
            if let Some(done) = done { done(Err(gone.clone())); }
            return None;
        }
        if session.is_some_and(|s| lock(&self.fallen).contains(s)) {
            if let Some(done) = done { done(Err("a pagina fechou".into())); }
            return None;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session { message["sessionId"] = session.into(); }
        if let Some(done) = done { lock(&self.pending).insert(id, (session.map(str::to_owned), done)); }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        if let Err(e) = lock(&self.writer).write_all(&bytes) {
            // Sem o pipe não haverá resposta: quem espera recebe o erro agora.
            if let Some((_, done)) = lock(&self.pending).remove(&id) { done(Err(format!("{EXITED}: o Chromium fechou: {e}"))); }
        }
        Some(id)
    }

    /// Envia já; o futuro só espera a resposta. O Ardia deixa prints de página parada sem resposta, e um novo pedido
    /// solta o anterior: o print é reenviado, e vale a primeira resposta.
    fn request(self: &Arc<Self>, session: Option<&str>, method: &str, params: Value) -> impl Future<Output = Reply> + Send + use<> {
        let (tx, mut replies) = futures::channel::mpsc::unbounded();
        let done = move || -> Done { let tx = tx.clone(); Box::new(move |reply| { let _ = tx.unbounded_send(reply); }) };
        let first = done();
        let mut resend = self.resend.as_ref().filter(|_| method == SHOT)
            .map(|clock| (clock.clone(), Shots { wire: Arc::downgrade(self), ids: Vec::new() }, session.map(str::to_owned), session.is_some_and(|s| self.tapped(s)), params.clone(), done));
        let id = self.send(session, method, params, Some(first));
        if let Some((_, shots, ..)) = &mut resend { shots.ids.extend(id); }
        async move {
            // Vive até o fim da espera: solta os pedidos que ficaram sem resposta.
            let mut shots = None;
            if let Some((clock, sent, session, client, params, done)) = resend {
                let shots = shots.insert(sent);
                for n in 0..SHOT_RESENDS {
                    let timer = clock.timer(SHOT_RESEND * 2u32.pow(n));
                    if let Either::Left((Some(reply), _)) = select(replies.next(), timer).await { return reply; }
                    let Some(wire) = shots.wire.upgrade() else { break };
                    // O cliente de fora desconectou: nada novo sai na sessão que era dele.
                    if client && !session.as_deref().is_some_and(|s| wire.tapped(s)) { return Err("o cliente saiu".into()); }
                    shots.ids.extend(wire.send(session.as_deref(), SHOT, params.clone(), Some(done())));
                }
            }
            replies.next().await.unwrap_or_else(|| Err("o Chromium fechou".into()))
        }
    }

    /// A sessão é de um cliente CDP de fora.
    fn tapped(&self, session: &str) -> bool { lock(&self.taps).values().any(|t| t.scope.contains(session)) }

    /// Sessão que caiu não responde o que já estava em curso: quem espera por ela recebe o erro agora.
    fn fail(&self, session: &str) {
        let gone: Vec<_> = lock(&self.pending).extract_if(|_, (s, _)| s.as_deref() == Some(session)).collect();
        for (_, (_, done)) in gone { done(Err("a pagina fechou".into())); }
    }
}

/// Os pedidos de um print com reenvio: respondido um, ou descartada a espera, os outros saem de `pending`.
struct Shots { wire: std::sync::Weak<Wire>, ids: Vec<u64> }

impl Drop for Shots {
    fn drop(&mut self) {
        let Some(wire) = self.wire.upgrade() else { return };
        let mut pending = lock(&wire.pending);
        for id in &self.ids { pending.remove(id); }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(PoisonError::into_inner) }

/// Texto do erro do CDP, o mesmo que o WebView2 devolve: o controlador reconhece "No node", "SyntaxError" etc.
fn reply_of(message: &Value) -> Reply {
    match message.get("error") {
        Some(error) => Err(error["message"].as_str().map_or_else(|| error.to_string(), str::to_owned)),
        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
    }
}

pub struct Browser {
    wire: Arc<Wire>,
    kind: Kind,
    /// Escala do processo (`--force-device-scale-factor`): a de todo quadro do screencast.
    scale: f32,
    /// `true` quando o binário é `chrome-headless-shell` (sem barra de janela, `decoration = 0`).
    is_shell: bool,
    /// (sessão, evento) → ouvintes.
    handlers: RefCell<HashMap<(String, String), Vec<Handler>>>,
    /// Evento do navegador (`Target.*`, `CLOSED`) → (sessão dona, ouvinte); sai junto com a sessão dona.
    watchers: RefCell<HashMap<String, Vec<(String, Handler)>>>,
    /// Abas que o Chromium abre sozinho ao nascer; o primeiro navegador as fecha.
    initial: RefCell<Vec<String>>,
    /// Páginas que os navegadores do app abriram; qualquer outra é janela que a página abriu.
    owned: RefCell<HashSet<String>>,
    /// Páginas que caíram. Sem renderer a página cai antes do `createTarget` responder, quando ninguém a ouve ainda.
    /// ponytail: só cresce; queda é rara e o processo doente é trocado.
    crashed: RefCell<HashSet<String>>,
    /// Aperto de mão do processo que nasceu sem travar a interface; `None` quando já respondeu.
    ready: RefCell<Option<Ready>>,
    /// Sincronização inicial dos cookies do Ardia no perfil do painel (`None` quando desnecessária).
    ardia_sync: RefCell<Option<Shared<LocalBoxFuture<'static, ()>>>>,
    /// Banco de cookies do Chromium que o perfil novo do assistente ainda não recebeu, e esse perfil.
    logins: RefCell<Option<(PathBuf, PathBuf)>>,
    /// O navegador do assistente que entrega textura da placa (`fluid`).
    is_fluid: bool,
    /// Resposta de `Browser.getVersion` guardada no aperto de mão para configurar o User-Agent antes da 1ª navegação.
    version: RefCell<Value>,
    /// Sessões temporárias criadas pelo `Target.setAutoAttach` (targetId → sessionId) para aplicar o User-Agent antes
    /// da primeira requisição de popups; liberadas quando a sessão própria do alvo assume ou quando o alvo fecha.
    auto_sessions: RefCell<HashMap<String, String>>,
    /// Porta do SOCKS de um servidor remoto → contexto com esse proxy, um só para todas as sessões dele: os cookies de
    /// `localhost` de lá não se misturam com os daqui. Vivem enquanto o processo vive.
    proxied: RefCell<HashMap<u16, Shared<LocalBoxFuture<'static, Result<String, String>>>>>,
    downloads: RefCell<Downloads>,
    /// Assistente próprio no `chrome-headless-shell`, que não tem permissão por origem: a única que pode abrir o microfone.
    mic_origins: RefCell<HashMap<String, String>>,
    _drain: RefCell<Option<Task<()>>>,
}

/// Qual Chromium compartilhado: o do painel e dos sites (perfil com cookies e login) ou o das páginas que o agente
/// publica na conversa, que só abrem contextos próprios, ou o do assistente próprio, com o login dele e o microfone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Kind { Panel, Pages, Assistant }

impl Kind {
    /// O painel fica em 1 e emula a escala da janela por alvo. As páginas da conversa usam a escala nativa da janela
    /// (passada ao abrir), evitando o downscale bilinear da GPU que borra texto e multiplica pixels.
    fn resolve_scale(self, requested: f32) -> f32 {
        match self { Kind::Panel => 1.0, Kind::Pages | Kind::Assistant => launch::valid_scale(requested) }
    }

    fn folder(self) -> &'static str { match self { Kind::Panel => "chromium", Kind::Pages => "chromium-pages", Kind::Assistant => "chromium-assistant" } }

    /// Só o painel baixa: as páginas da conversa e a do assistente recusam.
    fn downloads(self) -> bool { self == Kind::Panel }
}

/// Downloads do Chromium do painel: o arquivo nasce em `<preparo>/<guid>` e, concluído, vai para a pasta Downloads com
/// nome limpo e único. Mora no `Browser`, não na sessão: o andamento chega sem sessão, e o download segue depois que a
/// aba fecha.
struct Downloads {
    /// Pasta final e a de preparo dentro dela; sem elas o download é negado e nada é acompanhado.
    dirs: Option<(PathBuf, PathBuf)>,
    /// Alvo de uma aba → quem recebe os downloads dela.
    owners: HashMap<String, Owner>,
    /// Alvo → a página que o abriu.
    openers: HashMap<String, String>,
    /// Alvos que já mostraram um documento.
    shown: HashSet<String>,
    /// Sessão → alvo: o `Page.downloadWillBegin` só traz a sessão.
    sessions: HashMap<String, String>,
    /// Quadro filho (iframe) → alvo da aba onde ele está, pelo `Page.frameAttached` da aba. O
    /// `Browser.downloadWillBegin` de um iframe de outro site traz só o quadro: sem isto ele não teria dona.
    frames: HashMap<String, String>,
    /// guid → dona e o estado. A dona é copiada no início: a aba pode fechar no meio, e o andamento e o Cancelar (que
    /// pede o contexto) ainda são dela. Sem dona ainda: o aviso da página não chegou.
    active: HashMap<String, (Option<Owner>, model::Download)>,
    /// Cancelados por não ter aba dona, ou negados sem pasta de preparo: o resto do andamento deles é ignorado.
    refused: HashSet<String>,
    /// Procura a pasta de preparo de novo enquanto ela falta; o teste troca por uma que não toca o disco.
    find_dirs: fn() -> Result<(PathBuf, PathBuf), String>,
    diary: fn(&str),
}

#[derive(Clone)]
struct Owner {
    sink: Rc<dyn Fn(model::Download)>,
    context: Option<String>,
}

impl Downloads {
    fn new() -> Self {
        Downloads { dirs: None, owners: HashMap::new(), openers: HashMap::new(), shown: HashSet::new(), sessions: HashMap::new(),
            frames: HashMap::new(), active: HashMap::new(), refused: HashSet::new(), find_dirs: staging_dirs, diary: diary_line }
    }
}

fn diary_line(line: &str) {
    eprintln!("{line}");
    crate::log_line(line);
}

/// `Browser.setDownloadBehavior`: com pasta de preparo o Chromium grava `<pasta>/<guid>` e avisa o andamento; sem ela,
/// nega. `watch` (o painel): negado ainda avisa o início, para a aba mostrar a falha e a pasta ser procurada de novo.
/// Por contexto: o de um servidor remoto não herda o do perfil.
fn download_behavior(staging: Option<&str>, watch: bool, context: Option<&str>) -> Value {
    let mut params = match staging {
        Some(path) => json!({"behavior": "allowAndName", "downloadPath": path, "eventsEnabled": true}),
        None if watch => json!({"behavior": "deny", "eventsEnabled": true}),
        None => json!({"behavior": "deny"}),
    };
    if let Some(context) = context { params["browserContextId"] = context.into(); }
    params
}

/// Cookie de `localhost` / loopback nunca é copiado entre máquinas: cada servidor remoto preserva o próprio `localhost`.
pub fn is_loopback_cookie(cookie: &Value) -> bool {
    let host = match cookie["domain"].as_str() {
        Some(d) => d.trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase(),
        None => match cookie["url"].as_str().and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_owned)) {
            Some(h) => h.trim_end_matches('.').to_ascii_lowercase(),
            None => return false,
        },
    };
    let clean = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost"
        || host.ends_with(".localhost")
        || clean.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback())
}

/// Sobe a cada gravação dos cookies do Ardia no perfil: o contexto remoto que leu o perfil antes dela lê de novo.
pub(super) static ARDIA_WRITES: AtomicU64 = AtomicU64::new(0);

/// Grava `cookies` num contexto do Chromium pelo endpoint do Browser (`None` = perfil padrão em disco); devolve quantos
/// o Chromium aceitou.
async fn set_context_cookies(browser: &Browser, context: Option<&str>, cookies: &[Value]) -> usize {
    if cookies.is_empty() { return 0; }
    let mut batch = json!({"cookies": cookies});
    if let Some(ctx) = context { batch["browserContextId"] = ctx.into(); }
    if let Err(err) = browser.call(None, "Storage.setCookies", batch).await {
        let mut written = 0usize;
        for cookie in cookies {
            let mut one = json!({"cookies": [cookie]});
            if let Some(ctx) = context { one["browserContextId"] = ctx.into(); }
            if browser.call(None, "Storage.setCookies", one).await.is_ok() { written += 1; }
        }
        if written == 0 {
            eprintln!("[nav] cookies: falha ao gravar {} cookie(s) no contexto ({err})", cookies.len());
        }
        return written;
    }
    cookies.len()
}

/// A pasta Downloads e a de preparo deste processo (`downloads::staging_dirs`). Sem ela, o download é negado.
fn staging_dirs() -> Result<(PathBuf, PathBuf), String> {
    match downloads::staging_dirs() {
        // O caminho vai ao Chromium em JSON: fora de UTF-8 não dá para dizer.
        Ok((dest, staging)) if staging.to_str().is_some() => Ok((dest, staging)),
        Ok(_) => Err("pasta de downloads fora de UTF-8".into()),
        Err(e) => Err(format!("sem pasta de preparo dos downloads ({e})")),
    }
}

fn new_download(guid: &str, params: &Value, state: model::DownloadState) -> model::Download {
    model::Download { guid: guid.to_owned(), file: downloads::clean_name(params["suggestedFilename"].as_str().unwrap_or("")),
        url: params["url"].as_str().unwrap_or("").to_owned(), received: 0, total: None, state }
}

/// O guid vira nome de arquivo na pasta de preparo: só o formato que o Chromium usa.
fn valid_guid(guid: &str) -> bool { !guid.is_empty() && guid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') }

impl Downloads {
    /// Dona de um download que nasceu no alvo `frame`, e o alvo vazio a fechar. Alvo que já mostrou um documento é o
    /// dono; página que uma aba abriu e que não mostrou nada (link `_blank` que virou download) devolve à aba e fecha.
    /// Iframe conhecido conta como a aba onde está.
    fn owner_of(&self, frame: &str) -> Option<(String, Option<String>)> {
        let frame = self.frames.get(frame).map_or(frame, String::as_str);
        let owned = self.owners.contains_key(frame);
        if owned && self.shown.contains(frame) { return Some((frame.to_owned(), None)); }
        if let Some(opener) = self.openers.get(frame).filter(|o| o.as_str() != frame && self.owners.contains_key(o.as_str())) {
            return Some((opener.clone(), Some(frame.to_owned())));
        }
        owned.then(|| (frame.to_owned(), None))
    }
}

/// Arquivo concluído na pasta de preparo → Downloads, com nome único.
fn settle(dest: &Path, name: &str, from: &Path, diary: fn(&str)) -> model::DownloadState {
    match downloads::settle(dest, name, from) {
        Ok((path, left)) => {
            if let Some(e) = left { diary(&format!("[nav] download copiado para {}, mas o arquivo de preparo ficou: {e}", path.display())); }
            model::DownloadState::Completed { path }
        }
        Err(e) => model::DownloadState::Failed { reason: e.to_string() },
    }
}

/// Segura o Chromium das páginas após a última sair, evitando cold start ao trocar de conversa.
const PAGES_IDLE_HOLD: Duration = Duration::from_secs(45);
/// Segura o Chromium do painel por um instante ao trocar de motor (usuário ↔ agente), evitando fechar e subir outro.
const PANEL_SWAP_HOLD: Duration = Duration::from_secs(15);

/// Thread que espera o Chromium anterior soltar o `SingletonLock` do perfil; um `spawn` imediato aguarda ela antes de
/// abrir outro processo na mesma pasta (evita saída com código 21 `RESULT_CODE_PROFILE_IN_USE`).
static EXITING: Mutex<[Option<Arc<Exit>>; 3]> = Mutex::new([None, None, None]);

/// A saída de um Chromium que todos os `Starter::browser` do mesmo perfil esperam, não só o primeiro.
#[derive(Default)]
struct Exit { done: Mutex<bool>, cv: Condvar }

impl Exit {
    fn wait(&self) {
        let mut done = lock(&self.done);
        while !*done { done = self.cv.wait(done).unwrap_or_else(PoisonError::into_inner); }
    }

    fn finish(&self) {
        *lock(&self.done) = true;
        self.cv.notify_all();
    }
}

/// Marca a saída como terminada em qualquer caminho da thread, inclusive pânico.
struct Finish(Arc<Exit>);
impl Drop for Finish { fn drop(&mut self) { self.0.finish(); } }

thread_local! {
    static SHARED: RefCell<[Weak<Browser>; 3]> = RefCell::new([Weak::new(), Weak::new(), Weak::new()]);
    static PAGES_HOLD: RefCell<Option<(Rc<Browser>, Task<()>)>> = const { RefCell::new(None) };
    static PANEL_HOLD: RefCell<Option<(Rc<Browser>, Task<()>)>> = const { RefCell::new(None) };
}

impl Browser {
    /// Aguarda fora da thread da UI um processo anterior do mesmo perfil soltar o `SingletonLock`.
    pub async fn wait_previous_exit(kind: Kind, background: &BackgroundExecutor) {
        let prev = lock(&EXITING)[kind as usize].clone();
        if let Some(exit) = prev {
            background.spawn(async move { exit.wait() }).await;
        }
    }

    /// Segura o processo `Kind::Panel` por `PANEL_SWAP_HOLD` para sobreviver à troca de motor da única aba aberta.
    pub fn hold_panel_briefly(executor: &ForegroundExecutor, background: &BackgroundExecutor) {
        let Some(browser) = Self::current(Kind::Panel) else { return };
        let weak = Rc::downgrade(&browser);
        let timer = background.timer(PANEL_SWAP_HOLD);
        let task = executor.spawn(async move {
            timer.await;
            let expired = PANEL_HOLD.with(|slot| {
                let matches = slot.borrow().as_ref()
                    .is_some_and(|(held, _)| weak.upgrade().is_some_and(|b| Rc::ptr_eq(held, &b)));
                matches.then(|| slot.borrow_mut().take()).flatten()
            });
            drop(expired);
        });
        let old = PANEL_HOLD.with(|slot| slot.borrow_mut().replace((browser, task)));
        drop(old);
    }

    /// Segura o processo `Kind::Pages` por `PAGES_IDLE_HOLD` se ainda estiver vivo; renova o prazo a cada chamada.
    pub fn hold_pages_idle(executor: &ForegroundExecutor, background: &BackgroundExecutor) {
        let Some(browser) = Self::current(Kind::Pages) else { return };
        let weak = Rc::downgrade(&browser);
        let timer = background.timer(PAGES_IDLE_HOLD);
        let task = executor.spawn(async move {
            timer.await;
            let expired = PAGES_HOLD.with(|slot| {
                let matches = slot.borrow().as_ref()
                    .is_some_and(|(held, _)| weak.upgrade().is_some_and(|b| Rc::ptr_eq(held, &b)));
                matches.then(|| slot.borrow_mut().take()).flatten()
            });
            drop(expired);
        });
        let old = PAGES_HOLD.with(|slot| slot.borrow_mut().replace((browser, task)));
        drop(old);
    }

    /// Solta o processo `Kind::Pages` (e eventual retenção curta do `Kind::Panel`) em ociosidade/saída.
    pub fn drop_pages_idle() {
        let old = PAGES_HOLD.with(|slot| slot.borrow_mut().take());
        drop(old);
        let panel = PANEL_HOLD.with(|slot| slot.borrow_mut().take());
        drop(panel);
    }

    /// O Chromium em uso, ou um novo, sem esperar o processo responder: o aperto de mão corre sozinho e `ready` o
    /// espera. Para a interface não congelar enquanto o Chromium nasce.
    pub fn shared_async(executor: &ForegroundExecutor, background: &BackgroundExecutor, kind: Kind, requested_scale: f32) -> Result<Rc<Browser>, String> {
        let scale = kind.resolve_scale(requested_scale);
        if let Some(browser) = Self::current(kind) {
            if kind == Kind::Panel || (browser.scale - scale).abs() < 0.01 {
                return Ok(browser);
            }
            // Escala da janela mudou (monitor diferente): se só o grace period segurava o processo antigo, encerra já
            // de forma síncrona (sem corrida de SingletonLock) e sobe outro na escala nova.
            let held = PAGES_HOLD.with(|slot| {
                let matches = slot.borrow().as_ref().is_some_and(|(h, _)| Rc::ptr_eq(h, &browser));
                matches.then(|| slot.borrow_mut().take()).flatten()
            });
            drop(held);
            if Rc::strong_count(&browser) == 1 {
                browser.retire("escala da janela mudou");
                drop(browser);
            } else {
                return Ok(browser);
            }
        }
        // As páginas da conversa não fazem login: usam o shell leve quando instalado, mesmo com `full_chrome`/`ardia_browser` ligado.
        let fluid = (kind == Kind::Assistant).then(super::fluid::find).flatten();
        let mut profile = Self::profile(kind)?;
        let mut logins = None;
        let bin = match fluid {
            Some(bin) => {
                let chromium = std::mem::replace(&mut profile, crate::appearance::dir().ok_or("sem pasta de configuracao do app")?.join(super::fluid::PROFILE));
                logins = super::fluid::seed(&profile, &chromium);
                bin
            }
            None if kind == Kind::Pages => launch::find_for(false)?.to_path_buf(),
            None => launch::find_panel()?,
        };
        // Cookies trazidos do Chrome são do perfil do painel; o das páginas nem guarda login.
        let carry = (kind == Kind::Panel).then(|| super::carry::prepare(&profile)).flatten();
        let ardia = (kind == Kind::Panel).then(|| super::carry::prepare_ardia(&profile)).flatten();
        let browser = Self::spawn(&bin, &profile, kind, scale, executor, background)?;
        *browser.logins.borrow_mut() = logins.map(|cookies| (cookies, profile.clone()));
        let handshake = browser.handshake(&bin, background, kind).boxed_local().shared();
        if let Some(copy) = carry {
            let (ready, weak, profile, background) = (handshake.clone(), Rc::downgrade(&browser), profile.clone(), background.clone());
            executor.spawn(async move {
                if ready.await.is_err() { return; }
                if let Some(browser) = weak.upgrade() { super::carry::run(browser, profile, copy, background).await; }
            }).detach();
        }
        if let Some((ardia_db, stamp)) = ardia {
            let (ready, weak, background) = (handshake.clone(), Rc::downgrade(&browser), background.clone());
            let sync = async move {
                if ready.await.is_err() { return; }
                if let Some(browser) = weak.upgrade() { super::carry::sync_ardia(browser, profile, ardia_db, stamp, background).await; }
            }.boxed_local().shared();
            *browser.ardia_sync.borrow_mut() = Some(sync.clone());
            executor.spawn(sync).detach();
        }
        // Corre mesmo sem ninguém esperar: quem só aquece o processo não fica olhando.
        executor.spawn(handshake.clone()).detach();
        *browser.ready.borrow_mut() = Some(handshake);
        SHARED.with(|s| s.borrow_mut()[kind as usize] = Rc::downgrade(&browser));
        Ok(browser)
    }

    /// Resolve quando o processo já respondeu ao aperto de mão (na hora, se nasceu bloqueando).
    pub fn ready(&self) -> impl Future<Output = Result<(), String>> + use<> {
        let pending = self.ready.borrow().clone();
        async move { match pending { Some(ready) => ready.await, None => Ok(()) } }
    }

    /// Resolve quando a sincronização inicial de cookies do Ardia terminou (na hora quando não há pendência).
    pub fn ardia_sync(&self) -> impl Future<Output = ()> + use<> {
        let pending = self.ardia_sync.borrow().clone();
        async move { if let Some(sync) = pending { sync.await; } }
    }

    fn current(kind: Kind) -> Option<Rc<Browser>> { SHARED.with(|s| s.borrow()[kind as usize].upgrade()).filter(|b| b.alive()) }

    fn profile(kind: Kind) -> Result<std::path::PathBuf, String> {
        crate::appearance::dir().map(|d| d.join(kind.folder())).ok_or_else(|| "sem pasta de configuracao do app".into())
    }

    /// As chamadas saem já, nesta ordem: o `getTargets` chega antes de qualquer `createTarget` de quem vier depois, e
    /// as abas iniciais continuam sendo só as do nascimento.
    fn handshake(self: &Rc<Self>, bin: &Path, background: &BackgroundExecutor, kind: Kind) -> impl Future<Output = Result<(), String>> + use<> {
        let version = self.call(None, "Browser.getVersion", json!({}));
        let discover = self.call(None, "Target.setDiscoverTargets", json!({"discover": true}));
        let targets = self.call(None, "Target.getTargets", json!({}));
        // Sem isto o download cai na pasta do usuário sem ninguém acompanhar: no painel ele vai à pasta de preparo e é
        // acompanhado aqui; nas páginas da conversa, negado. Faz parte do aperto de mão, com o mesmo prazo.
        let dirs = kind.downloads().then(|| staging_dirs().inspect_err(|e| diary_line(&format!("[nav] {e}: download negado"))).ok()).flatten();
        let behavior = download_behavior(dirs.as_ref().and_then(|(_, staging)| staging.to_str()), kind.downloads(), None);
        self.downloads.borrow_mut().dirs = dirs;
        let downloads = self.call(None, "Browser.setDownloadBehavior", behavior);
        let (weak, timer, bin) = (Rc::downgrade(self), background.timer(LAUNCH_WAIT), bin.display().to_string());
        async move {
            let answers = async {
                let version = version.await?;
                let (_, targets, _) = (discover.await?, targets.await?, downloads.await?);
                if kind == Kind::Panel { diary_line(&format!("[nav] motor do painel: {bin} ({})", version["product"].as_str().unwrap_or("?"))); }
                if let Some(browser) = weak.upgrade() {
                    let needs_override = kind == Kind::Panel
                        && crate::browser::control::desktop_agent(&version)["userAgent"].as_str().is_some_and(|u| !u.is_empty());
                    *browser.version.borrow_mut() = version;
                    if needs_override {
                        // Pausa páginas novas (como popups OAuth de `window.open`) antes da 1ª requisição para aplicar
                        // o User-Agent Hangar antes de liberar o alvo.
                        browser.call(None, "Target.setAutoAttach", json!({
                            "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
                            "filter": [{"type": "page", "exclude": false}],
                        })).await?;
                    }
                }
                Ok::<_, String>(targets)
            };
            let answers = match futures::future::select(std::pin::pin!(answers), std::pin::pin!(timer)).await {
                futures::future::Either::Left((answers, _)) => answers,
                futures::future::Either::Right(_) => Err("tempo esgotado".into()),
            };
            let Some(browser) = weak.upgrade() else { return Err("o Chromium fechou".into()) };
            match answers {
                Ok(targets) => {
                    *browser.initial.borrow_mut() = targets["targetInfos"].as_array().into_iter().flatten()
                        .filter(|t| t["type"] == "page").filter_map(|t| t["targetId"].as_str().map(str::to_owned)).collect();
                    Ok(())
                }
                Err(e) => {
                    // Processo mudo não fica como o compartilhado: o próximo pedido sobe outro.
                    let e = format!("o Chromium ({bin}) nao respondeu: {e}");
                    browser.retire(&e);
                    Err(e)
                }
            }
        }
    }

    /// Processo, thread de leitura e entrega dos eventos; nenhuma espera pelo CDP.
    fn spawn(bin: &Path, profile: &Path, kind: Kind, scale: f32, executor: &ForegroundExecutor, background: &BackgroundExecutor) -> Result<Rc<Browser>, String> {
        let launched = launch::spawn(bin, profile, scale, kind != Kind::Pages, kind == Kind::Assistant)
            .map_err(|e| format!("o Chromium ({}) nao abriu: {e}", bin.display()))?;
        let wire = Wire::new(launched.writer, Some(launched.child), launch::is_ardia(bin).then(|| background.clone()));
        let (events, received) = async_channel::unbounded::<Value>();
        let reading = wire.clone();
        std::thread::Builder::new().name("chromium-pipe".into())
            .spawn(move || read(launched.reader, &reading, &events))
            .map_err(|e| e.to_string())?;
        let browser = Rc::new(Browser {
            wire, kind, scale, is_shell: launch::is_shell(bin), is_fluid: super::fluid::is(bin), logins: RefCell::default(), handlers: RefCell::default(), watchers: RefCell::default(),
            initial: RefCell::default(), owned: RefCell::default(), crashed: RefCell::default(), ready: RefCell::new(None),
            ardia_sync: RefCell::new(None), version: RefCell::new(Value::Null), auto_sessions: RefCell::default(), proxied: RefCell::default(),
            downloads: RefCell::new(Downloads::new()), mic_origins: RefCell::default(), _drain: RefCell::new(None),
        });
        let weak = Rc::downgrade(&browser);
        *browser._drain.borrow_mut() = Some(executor.spawn(async move {
            while let Ok(message) = received.recv().await {
                let Some(browser) = weak.upgrade() else { break };
                browser.dispatch(message);
            }
            if let Some(browser) = weak.upgrade() { browser.closed(); }
        }));
        Ok(browser)
    }

    pub fn alive(&self) -> bool { self.wire.alive() }

    pub fn scale(&self) -> f32 { self.scale }

    pub fn is_shell(&self) -> bool { self.is_shell }

    pub fn is_fluid(&self) -> bool { self.is_fluid }

    pub fn take_logins(&self) -> Option<(PathBuf, PathBuf)> { self.logins.take() }

    /// Descarta o navegador do assistente em uso: o próximo pedido sobe outro.
    pub fn retire_assistant(reason: &str) { if let Some(browser) = Self::current(Kind::Assistant) { browser.retire(reason); } }

    pub fn version(&self) -> Value { self.version.borrow().clone() }

    /// Nas próximas cargas da página desta sessão, só `origin` abre o microfone (`mic_guard`). Aba e faixa podem ter origens
    /// diferentes.
    pub fn guard_microphone(&self, session: &str, origin: &str) { self.mic_origins.borrow_mut().insert(session.to_owned(), origin.to_owned()); }

    pub fn mic_origin(&self, session: &str) -> Option<String> { self.mic_origins.borrow().get(session).cloned() }

    /// Solta a sessão temporária criada pelo `Target.setAutoAttach` depois que o alvo já recebeu a sessão própria.
    pub fn release_auto_session(&self, target: &str) {
        if let Some(sid) = self.auto_sessions.borrow_mut().remove(target) {
            self.wire.send(None, "Target.detachFromTarget", json!({"sessionId": sid}), None);
        }
    }

    /// O contexto com o SOCKS em `port` e o `bypass` daquele listener (cada porta é de um modo só). Aberturas
    /// simultâneas esperam a mesma criação (incluindo semeadura dos cookies); a que falhou sai do mapa para a próxima
    /// tentar de novo.
    pub fn proxied_context(self: &Rc<Self>, port: u16, bypass: &'static str, background: &BackgroundExecutor) -> impl Future<Output = Result<String, String>> + use<> {
        let shared = self.proxied.borrow_mut().entry(port).or_insert_with(|| {
            let call = self.call(None, "Target.createBrowserContext",
                json!({"proxyServer": format!("socks5://127.0.0.1:{port}"), "proxyBypassList": bypass}));
            let weak = Rc::downgrade(self);
            let bg = background.clone();
            async move {
                let created = call.await.and_then(|r| r["browserContextId"].as_str().map(str::to_owned).ok_or_else(|| "createBrowserContext sem id".into()));
                if created.is_err() && let Some(browser) = weak.upgrade() { browser.proxied.borrow_mut().remove(&port); }
                if let Ok(context) = &created && let Some(browser) = weak.upgrade() {
                    let staging = browser.downloads.borrow().dirs.as_ref().and_then(|(_, staging)| staging.to_str().map(str::to_owned));
                    let behavior = browser.call(None, "Browser.setDownloadBehavior", download_behavior(staging.as_deref(), true, Some(context.as_str())));
                    if let Err(e) = behavior.await { diary_line(&format!("[nav] download no contexto do servidor remoto: {e}")); }
                    // Máquinas do próprio dono (convidados/pares externos nunca recebem o canal do navegador):
                    // herdam os logins externos (exceto loopback) do perfil principal antes da 1ª aba abrir.
                    let _ = futures::future::select(std::pin::pin!(browser.ardia_sync()), std::pin::pin!(bg.timer(Duration::from_secs(2)))).await;
                    // O Ardia que gravar enquanto este contexto ainda não resolveu fica fora do `seed_resolved_proxied`:
                    // relê o perfil até não mudar. Sem `await` entre a conferência e o fim do futuro, nada escapa às duas.
                    loop {
                        let seen = ARDIA_WRITES.load(Ordering::Acquire);
                        match browser.call(None, "Storage.getCookies", json!({})).await {
                            Ok(reply) => {
                                let cookies: Vec<Value> = reply["cookies"].as_array().into_iter().flatten()
                                    .map(crate::browser::chrome_import::to_param)
                                    .filter(|c| !is_loopback_cookie(c))
                                    .collect();
                                set_context_cookies(&browser, Some(context), &cookies).await;
                            }
                            Err(e) => { eprintln!("[nav] cookies: falha ao ler perfil para o contexto remoto: {e}"); break; }
                        }
                        if ARDIA_WRITES.load(Ordering::Acquire) == seen { break; }
                    }
                }
                created
            }.boxed_local().shared()
        }).clone();
        shared
    }

    /// Propaga cookies externos (exceto loopback) para contextos remotos já prontos (`peek`, sem espera circular).
    pub async fn seed_resolved_proxied(&self, cookies: &[Value]) {
        let external: Vec<Value> = cookies.iter().filter(|c| !is_loopback_cookie(c)).cloned().collect();
        if external.is_empty() { return; }
        let contexts: Vec<String> = self.proxied.borrow().values()
            .filter_map(|c| c.peek()?.as_ref().ok().cloned())
            .collect();
        for ctx in contexts {
            set_context_cookies(self, Some(&ctx), &external).await;
        }
    }

    /// Espelha cookies trazidos manualmente (exceto loopback) no perfil principal em disco e nos contextos remotos
    /// ativos, para que nunca se percam ao reiniciar o app nem ao alternar entre usuário e agente.
    pub async fn mirror_cookies(self: &Rc<Self>, cookies: &[Value]) {
        let external: Vec<Value> = cookies.iter().filter(|c| !is_loopback_cookie(c)).cloned().collect();
        if external.is_empty() { return; }
        let kept = set_context_cookies(self, None, &external).await;
        if kept < external.len() {
            // A aba já tem os cookies; o que o perfil recusou some ao reiniciar o app e não chega aos contextos remotos novos.
            diary_line(&format!("[nav] cookies: {} de {} trazidos não ficaram no perfil do painel", external.len() - kept, external.len()));
        }
        let contexts: Vec<_> = self.proxied.borrow().values().cloned().collect();
        for fut in contexts {
            if let Ok(ctx) = fut.await {
                set_context_cookies(self, Some(&ctx), &external).await;
            }
        }
    }

    /// Este Chromium não serve mais (morreu no meio de uma abertura, não consegue criar página): sai já de cena, para o
    /// próximo pedido subir outro no mesmo perfil sem dois processos nele.
    /// ponytail: SIGKILL sem `Browser.close`; o que o processo doente ainda não gravou do perfil se perde.
    pub fn retire(&self, reason: &str) {
        if !self.wire.retire(reason) { return; }
        // Descarte também derruba as páginas de todas as sessões: vai ao diário, como a queda.
        let line = format!("[nav] Chromium descartado: {reason}");
        eprintln!("{line}");
        crate::log_line(&line);
        if let Some(mut child) = lock(&self.wire.child).take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    #[cfg(test)]
    pub(super) fn pid(&self) -> Option<u32> { lock(&self.wire.child).as_ref().map(Child::id) }

    /// Pastas de download num lugar descartável, e o diário num registro do teste.
    #[cfg(test)]
    pub(crate) fn contract_downloads(&self, dest: PathBuf, staging: PathBuf, diary: fn(&str)) {
        let mut downloads = self.downloads.borrow_mut();
        downloads.dirs = Some((dest, staging));
        downloads.diary = diary;
    }

    /// Sem pasta de preparo, procurada de novo por `find` a cada download.
    #[cfg(test)]
    pub(crate) fn contract_no_staging(&self, find: fn() -> Result<(PathBuf, PathBuf), String>, diary: fn(&str)) {
        let mut downloads = self.downloads.borrow_mut();
        downloads.dirs = None;
        downloads.find_dirs = find;
        downloads.diary = diary;
    }

    pub fn port(&self) -> Port { Port(self.wire.clone()) }

    pub fn own(&self, target: &str, owned: bool) {
        if owned { self.owned.borrow_mut().insert(target.to_owned()); } else { self.owned.borrow_mut().remove(target); }
    }

    pub fn owns(&self, target: &str) -> bool { self.owned.borrow().contains(target) }

    pub fn crashed(&self, target: &str) -> bool { self.crashed.borrow().contains(target) }

    /// Os downloads que nascem em `target` (ou na página vazia que ele abriu só para baixar) vão a `sink`. `context`: o
    /// contexto do alvo, que o `cancelDownload` pede.
    pub fn take_downloads(&self, target: &str, context: Option<&str>, sink: impl Fn(model::Download) + 'static) {
        self.downloads.borrow_mut().owners.insert(target.to_owned(), Owner { sink: Rc::new(sink), context: context.map(str::to_owned) });
    }

    /// Página do Chromium do painel que nenhum motor vai adotar: fecha, se o processo ainda existe.
    pub fn close_orphan(target: &str) {
        if let Some(browser) = Self::current(Kind::Panel) { drop(browser.call(None, "Target.closeTarget", json!({"targetId": target}))); }
    }

    /// A aba saiu: download novo nela não tem mais dona. O que ela já baixava segue com a dona copiada no início.
    pub fn drop_downloads(&self, target: &str) { self.downloads.borrow_mut().owners.remove(target); }

    /// O alvo já mostrava um documento quando foi adotado: download nele é dele, não de quem o abriu.
    pub fn mark_shown(&self, target: &str) { self.downloads.borrow_mut().shown.insert(target.to_owned()); }

    /// O botão Cancelar do painel; o `Browser.downloadProgress` `canceled` avisa a aba. O contexto vem do início do
    /// download: a aba que o pediu pode já ter fechado. O pedido sai já; o futuro diz se o Chromium recusou.
    pub fn cancel_download(&self, guid: &str) -> impl Future<Output = Result<(), String>> + use<> {
        let context = self.downloads.borrow().active.get(guid).and_then(|(owner, _)| owner.as_ref()?.context.clone());
        let mut params = json!({"guid": guid});
        if let Some(context) = context { params["browserContextId"] = context.into(); }
        let call = self.call(None, "Browser.cancelDownload", params);
        async move { call.await.map(|_| ()) }
    }

    /// A pasta de preparo voltou: o perfil e cada contexto de servidor remoto já criado passam a baixar nela.
    fn allow_downloads(&self, dirs: (PathBuf, PathBuf)) {
        let staging = dirs.1.to_str().map(str::to_owned);
        let diary = self.downloads.borrow().diary;
        self.downloads.borrow_mut().dirs = Some(dirs);
        let proxied: Vec<String> = self.proxied.borrow().values().filter_map(|c| c.peek()?.as_ref().ok().cloned()).collect();
        for context in std::iter::once(None).chain(proxied.iter().map(|c| Some(c.as_str()))) {
            self.wire.send(None, "Browser.setDownloadBehavior", download_behavior(staging.as_deref(), true, context), Some(Box::new(move |reply| {
                if let Err(e) = reply { diary(&format!("[nav] a pasta de preparo voltou, mas o download segue negado: {e}")); }
            })));
        }
    }

    /// `Page.downloadWillBegin` traz a sessão (a aba que pediu); `Browser.downloadWillBegin`, o quadro, que no frame
    /// principal é o próprio alvo. Os dois chegam; o primeiro que achar dona decide.
    fn download_begins(&self, params: &Value, frame: Option<&str>) {
        let Some(guid) = params["guid"].as_str().filter(|g| valid_guid(g)) else { return };
        let mut downloads = self.downloads.borrow_mut();
        if downloads.refused.contains(guid) { return; }
        let found = frame.and_then(|f| downloads.owner_of(f)).and_then(|(o, empty)| Some((downloads.owners.get(&o)?.clone(), empty)));
        if downloads.dirs.is_none() {
            // Sem pasta de preparo o Chromium já negou este: a aba vê a falha, e a pasta é procurada de novo para o próximo.
            let Some((owner, empty)) = found else { return };
            downloads.refused.insert(guid.to_owned());
            let (find, diary) = (downloads.find_dirs, downloads.diary);
            drop(downloads);
            let reason = match find() {
                Ok(dirs) => { self.allow_downloads(dirs); "a pasta de downloads voltou: baixe de novo".to_owned() }
                Err(e) => e,
            };
            diary(&format!("[nav] download {guid} negado: {reason}"));
            if let Some(empty) = empty { drop(self.call(None, "Target.closeTarget", json!({"targetId": empty}))); }
            return (owner.sink)(new_download(guid, params, model::DownloadState::Failed { reason }));
        }
        let entry = downloads.active.entry(guid.to_owned()).or_insert_with(|| (None, new_download(guid, params, model::DownloadState::InProgress)));
        if entry.0.is_some() { return; }
        let Some((owner, empty)) = found else { return };
        entry.0 = Some(owner.clone());
        let download = entry.1.clone();
        drop(downloads);
        if let Some(empty) = empty { drop(self.call(None, "Target.closeTarget", json!({"targetId": empty}))); }
        (owner.sink)(download);
    }

    fn download_progress(&self, params: &Value) {
        let Some(guid) = params["guid"].as_str().filter(|g| valid_guid(g)) else { return };
        let mut downloads = self.downloads.borrow_mut();
        let state = params["state"].as_str().unwrap_or("inProgress");
        let finished = state != "inProgress";
        if downloads.refused.contains(guid) {
            if finished {
                downloads.refused.remove(guid);
                if let Some((_, staging)) = &downloads.dirs { let _ = std::fs::remove_file(staging.join(guid)); }
            }
            return;
        }
        let Some((dest, staging)) = downloads.dirs.clone() else { return };
        let partial = staging.join(guid);
        let owner = downloads.active.get(guid).and_then(|(owner, _)| owner.clone());
        let Some(owner) = owner else {
            // Nenhuma aba pediu: a página da conversa aberta por endereço, ou um quadro que nenhuma aba conhece.
            downloads.active.remove(guid);
            if finished { let _ = std::fs::remove_file(&partial); } else { downloads.refused.insert(guid.to_owned()); }
            let diary = downloads.diary;
            drop(downloads);
            diary(&format!("[nav] download sem aba dona cancelado: {guid}"));
            drop(self.call(None, "Browser.cancelDownload", json!({"guid": guid})));
            return;
        };
        let diary = downloads.diary;
        let Some((_, download)) = downloads.active.get_mut(guid) else { return };
        download.received = params["receivedBytes"].as_f64().map_or(download.received, |b| b as u64);
        download.total = params["totalBytes"].as_f64().filter(|b| *b > 0.).map(|b| b as u64);
        download.state = match state {
            // Concluir é um `rename` na mesma partição; a cópia de reserva, rara, roda aqui mesmo.
            "completed" => settle(&dest, &download.file, &partial, diary),
            "canceled" => { let _ = std::fs::remove_file(&partial); model::DownloadState::Canceled }
            _ => model::DownloadState::InProgress,
        };
        let download = download.clone();
        if finished { downloads.active.remove(guid); }
        if let model::DownloadState::Failed { reason } = &download.state { diary(&format!("[nav] download {guid} nao foi para Downloads: {reason}")); }
        drop(downloads);
        (owner.sink)(download);
    }

    /// Fecha as abas que nasceram com o processo, depois que já existe outra (sem nenhuma o Chromium sairia).
    pub fn close_initial(&self) {
        for target in self.initial.take() { drop(self.call(None, "Target.closeTarget", json!({"targetId": target}))); }
    }

    /// O pipe fechou: o Chromium saiu e levou os downloads em curso. Cada um vira falha na aba dona (sem isso a linha
    /// ficaria em "baixando" para sempre), e o arquivo de preparo dele sai.
    fn closed(&self) {
        let (ended, staging, diary) = {
            let mut downloads = self.downloads.borrow_mut();
            downloads.refused.clear();
            let staging = downloads.dirs.as_ref().map(|(_, staging)| staging.clone());
            (downloads.active.drain().collect::<Vec<_>>(), staging, downloads.diary)
        };
        for (guid, (owner, mut download)) in ended {
            if let Some(staging) = &staging { let _ = std::fs::remove_file(staging.join(&guid)); }
            diary(&format!("[nav] download {guid} interrompido: o Chromium fechou"));
            let Some(owner) = owner else { continue };
            download.state = model::DownloadState::Failed { reason: "o navegador fechou".into() };
            (owner.sink)(download);
        }
        self.notify(CLOSED, Value::Null);
    }

    /// A aba da sessão começou um download, mostrou um documento (download depois disso é dela) ou ganhou/perdeu um
    /// iframe (download nele é dela).
    fn page_event(&self, session: &str, method: &str, params: &Value) {
        let Some(target) = self.downloads.borrow().sessions.get(session).cloned() else { return };
        if method == "Page.downloadWillBegin" { return self.download_begins(params, Some(&target)); }
        let mut downloads = self.downloads.borrow_mut();
        match method {
            "Page.frameAttached" => if let Some(id) = params["frameId"].as_str() { downloads.frames.insert(id.to_owned(), target); },
            // `swap`: o quadro só mudou de processo (virou iframe de outro site) e continua na aba.
            "Page.frameDetached" => if params["reason"] != "swap" && let Some(id) = params["frameId"].as_str() { downloads.frames.remove(id); },
            _ => {
                let frame = &params["frame"];
                if !frame["parentId"].is_null() {
                    if let Some(id) = frame["id"].as_str() { downloads.frames.insert(id.to_owned(), target); }
                } else if !matches!(frame["url"].as_str(), None | Some("" | "about:blank")) {
                    downloads.shown.insert(target);
                }
            }
        }
    }

    fn notify(&self, method: &str, params: Value) {
        // Clonados antes de chamar: o ouvinte pode registrar outro sem o mapa estar emprestado.
        let watchers: Vec<Handler> = self.watchers.borrow().get(method).into_iter().flatten().map(|(_, h)| h.clone()).collect();
        for handler in watchers { (handler.borrow_mut())(params.clone()); }
    }

    fn dispatch(&self, message: Value) {
        let Some(method) = message["method"].as_str() else { return };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if method == "Target.targetCrashed" && let Some(id) = params["targetId"].as_str() { self.crashed.borrow_mut().insert(id.to_owned()); }
        // Alvo fechado pelo app segue dele até sumir: um popup largado ainda manda `targetInfoChanged` e, sem dono,
        // seria aberto na página que o abriu.
        if method == "Target.targetDestroyed" && let Some(id) = params["targetId"].as_str() {
            self.owned.borrow_mut().remove(id);
            self.auto_sessions.borrow_mut().remove(id);
            let mut downloads = self.downloads.borrow_mut();
            downloads.openers.remove(id);
            downloads.shown.remove(id);
            downloads.frames.retain(|_, tab| tab != id);
        }
        if matches!(method, "Target.targetCreated" | "Target.targetInfoChanged")
            && let (Some(id), Some(opener)) = (params["targetInfo"]["targetId"].as_str(), params["targetInfo"]["openerId"].as_str().filter(|o| !o.is_empty())) {
            self.downloads.borrow_mut().openers.insert(id.to_owned(), opener.to_owned());
        }
        let Some(session) = message["sessionId"].as_str() else {
            match method {
                "Browser.downloadWillBegin" => self.download_begins(&params, params["frameId"].as_str()),
                "Browser.downloadProgress" => self.download_progress(&params),
                // Alvo pausado pelo `Target.setAutoAttach`: aplica o User-Agent Hangar antes de liberar a 1ª requisição.
                "Target.attachedToTarget" if params["waitingForDebugger"] == true => {
                    if let Some(sid) = params["sessionId"].as_str() {
                        if params["targetInfo"]["type"] == "page" && let Some(tid) = params["targetInfo"]["targetId"].as_str() {
                            let agent = crate::browser::control::desktop_agent(&self.version.borrow());
                            if agent["userAgent"].as_str().is_some_and(|u| !u.is_empty()) {
                                self.wire.send(Some(sid), "Emulation.setUserAgentOverride", agent, None);
                            }
                            if let Some(old) = self.auto_sessions.borrow_mut().insert(tid.to_owned(), sid.to_owned()) {
                                self.wire.send(None, "Target.detachFromTarget", json!({"sessionId": old}), None);
                            }
                        }
                        self.wire.send(Some(sid), "Runtime.runIfWaitingForDebugger", json!({}), None);
                    }
                }
                _ => {}
            }
            return self.notify(method, params);
        };
        if matches!(method, "Page.downloadWillBegin" | "Page.frameNavigated" | "Page.frameAttached" | "Page.frameDetached") {
            self.page_event(session, method, &params);
        }
        let handlers = self.handlers.borrow().get(&(session.to_owned(), method.to_owned())).cloned().unwrap_or_default();
        for handler in handlers { (handler.borrow_mut())(params.clone()); }
    }

    /// Envia já; o futuro só espera a resposta. Descartar o futuro não cancela o comando.
    pub fn call(&self, session: Option<&str>, method: &str, params: Value) -> impl Future<Output = Reply> + use<> {
        self.wire.request(session, method, params)
    }

    pub fn on(&self, session: &str, event: &str, f: impl FnMut(Value) + 'static) {
        let handler: Handler = Rc::new(RefCell::new(f));
        self.handlers.borrow_mut().entry((session.to_owned(), event.to_owned())).or_default().push(handler);
    }

    /// Evento do navegador, ouvido enquanto a sessão `owner` existir.
    pub fn watch(&self, owner: &str, event: &str, f: impl FnMut(Value) + 'static) {
        let handler: Handler = Rc::new(RefCell::new(f));
        self.watchers.borrow_mut().entry(event.to_owned()).or_default().push((owner.to_owned(), handler));
    }

    /// Quadros desta sessão vão ao `sink`, sem confirmação: quem os desenha confirma com o `acker`.
    pub fn sink(&self, session: &str, sink: Sink) { lock(&self.wire.sinks).insert(session.to_owned(), sink); }

    pub fn acker(&self, session: &str) -> Acker {
        let (wire, session) = (self.wire.clone(), session.to_owned());
        Box::new(move |id| { wire.send(Some(&session), "Page.screencastFrameAck", json!({"sessionId": id}), None); })
    }

    fn forget(&self, session: &str) {
        self.downloads.borrow_mut().sessions.remove(session);
        self.handlers.borrow_mut().retain(|(s, _), _| s != session);
        for list in self.watchers.borrow_mut().values_mut() { list.retain(|(owner, _)| owner != session); }
        lock(&self.wire.sinks).remove(session);
    }
}

/// Evento sintético entregue a quem ouve o navegador quando o pipe fecha.
pub const CLOSED: &str = "Hangar.closed";
/// Início do erro de toda chamada a um Chromium que saiu sozinho (queda) ou que o app descartou.
pub const EXITED: &str = "chromium_exited";
pub const RETIRED: &str = "chromium_retired";

impl Drop for Browser {
    fn drop(&mut self) {
        // Saída limpa primeiro: o perfil é persistente, e o SIGKILL perde cookies e localStorage ainda não gravados.
        self.wire.asked.store(true, Ordering::SeqCst);
        self.wire.send(None, "Browser.close", json!({}), None);
        let Some(mut child) = lock(&self.wire.child).take() else { return };
        let kind = self.kind;
        let exit = Arc::new(Exit::default());
        // A espera (até 2 s) fora da thread da tela; encadeia qualquer saída pendente e fica em `EXITING` para que todo
        // `Starter::browser` seguinte aguarde fora da UI antes de subir outro processo no mesmo perfil.
        let prev = lock(&EXITING)[kind as usize].replace(exit.clone());
        let finish = Finish(exit);
        let waited = std::thread::Builder::new().name("chromium-exit".into()).spawn(move || {
            let _finish = finish;
            if let Some(prev) = prev { prev.wait(); }
            for _ in 0..40 {
                if !matches!(child.try_wait(), Ok(None)) { return; }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        // Sem thread, o fecho cai junto com o `Err`: o `Finish` dentro dele solta quem espera.
        if let Err(e) = waited { eprintln!("[nav] sem thread para fechar o Chromium: {e}"); }
    }
}

/// Lê mensagens terminadas em NUL. Respostas resolvem quem espera; quadros com dono vão ao dono; o resto vai à interface.
fn read(reader: std::io::PipeReader, wire: &Wire, events: &async_channel::Sender<Value>) {
    let mut reader = BufReader::with_capacity(1 << 20, reader);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(0, &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if buffer.last() == Some(&0) { buffer.pop(); }
        let Ok(message) = serde_json::from_slice::<Value>(&buffer) else { continue };
        route(message, wire, events);
    }
    // Antes de soltar quem espera: o erro deles já diz como o processo saiu.
    let _ = wire.gone.set(exited(wire));
    let gone = wire.gone.get().cloned().unwrap_or_default();
    for (_, (_, done)) in lock(&wire.pending).drain() { done(Err(gone.clone())); }
    // O socket de cada cliente de fora fecha depois de entregar o que já estava na fila.
    for (_, tap) in lock(&wire.taps).drain() { tap.out.close(); }
    events.close();
}

/// Recolhe o processo que fechou o pipe e diz como ele saiu; queda que o app não pediu vai ao diário com o fim do
/// `chromium.log`.
fn exited(wire: &Wire) -> String {
    let child = lock(&wire.child).take();
    let status = child.and_then(|mut child| {
        // O pipe fecha na saída do processo: a espera é de instantes. Pipe fechado com o processo ainda de pé (travado)
        // não segura a thread; ele é morto.
        for _ in 0..40 {
            if let Ok(Some(status)) = child.try_wait() { return Some(status); }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        child.wait().ok()
    });
    let how = status.map_or_else(|| "saida desconhecida".to_owned(), |s| {
        use std::os::unix::process::ExitStatusExt;
        s.signal().map_or_else(|| format!("codigo {}", s.code().unwrap_or(-1)), |n| format!("sinal {n}"))
    });
    let reason = format!("{EXITED}: o Chromium fechou ({how})");
    if !wire.asked.load(Ordering::SeqCst) {
        let tail = std::fs::read_to_string(launch::log_path().unwrap_or_default()).map(|log| crash_tail(&log)).unwrap_or_default();
        let line = format!("[nav] {reason}; fim do chromium.log: {tail}");
        eprintln!("{line}");
        crate::log_line(&line);
    }
    reason
}

/// As últimas linhas de texto do `chromium.log`, sem os quadros da pilha e os registradores que o Chromium despeja na
/// queda: o que sobra diz o sinal e o que vinha acontecendo.
fn crash_tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with(' ')).collect();
    lines[lines.len().saturating_sub(6)..].iter().map(|l| l.chars().take(200).collect::<String>()).collect::<Vec<_>>().join(" | ")
}

fn route(mut message: Value, wire: &Wire, events: &async_channel::Sender<Value>) {
    if let Some(id) = message["id"].as_u64() {
        if let Some((_, done)) = lock(&wire.pending).remove(&id) { done(reply_of(&message)); }
        return;
    }
    if tapped(&message, wire) { return; }
    // A rede fica ligada em toda aba: pedaço de vídeo e quadro de WebSocket, que ninguém ouve, não vão à interface.
    if message["method"].as_str().is_some_and(|m| m.starts_with("Network.") && !crate::browser::control::EVENTS.contains(&m)) { return; }
    if message["method"] == "Page.screencastFrame"
        && let Some(session) = message["sessionId"].as_str().map(str::to_owned)
        && lock(&wire.sinks).contains_key(&session)
    {
        // Os parâmetros vão inteiros ao dono, sem copiar o quadro; ele confirma depois de desenhar.
        if let Some(sink) = lock(&wire.sinks).get(&session) { sink(message["params"].take()); }
        return;
    }
    let _ = events.try_send(message);
}

/// Evento de sessão de um cliente de fora vai só a ele. O fim de uma sessão dele no nível do navegador
/// (`Target.detachedFromTarget`) vai a ele e segue também para a interface, que confere se era dela.
fn tapped(message: &Value, wire: &Wire) -> bool {
    let mut taps = lock(&wire.taps);
    if taps.is_empty() { return false; }
    let (method, child) = (message["method"].as_str().unwrap_or(""), message["params"]["sessionId"].as_str());
    let Some(session) = message["sessionId"].as_str() else {
        if method == "Target.detachedFromTarget" && let Some(child) = child
            && let Some(tap) = taps.values_mut().find(|t| t.scope.contains(child)) {
            tap.scope.remove(child);
            let _ = tap.out.try_send(message.to_string());
            drop(taps);
            wire.fail(child);
        }
        return false;
    };
    let Some(tap) = taps.values_mut().find(|t| t.scope.contains(session)) else { return false };
    let _ = tap.out.try_send(message.to_string());
    match (method, child) {
        ("Target.attachedToTarget", Some(child)) => { tap.scope.insert(child.to_owned()); }
        ("Target.detachedFromTarget", Some(child)) => {
            tap.scope.remove(child);
            drop(taps);
            // O que o cliente ainda esperava dessa sessão não vai ser respondido.
            wire.fail(child);
        }
        _ => {}
    }
    true
}

/// O pipe visto de qualquer thread, para o cliente CDP de fora: cada comando ganha um id novo do `Wire` (nunca
/// colide com os do app) e os eventos chegam filtrados pelas sessões do cliente.
#[derive(Clone)]
pub struct Port(Arc<Wire>);

impl Port {
    pub fn call(&self, session: Option<&str>, method: &str, params: Value) -> impl Future<Output = Reply> + Send + use<> {
        self.0.request(session, method, params)
    }

    /// Registra um cliente; `out` é fechado (para todos os remetentes) quando o Chromium cai.
    pub fn tap(&self, out: async_channel::Sender<String>) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        lock(&self.0.taps).insert(id, Tapped { scope: HashSet::new(), out });
        id
    }

    pub fn adopt(&self, tap: u64, session: &str) {
        if let Some(t) = lock(&self.0.taps).get_mut(&tap) { t.scope.insert(session.to_owned()); }
    }

    pub fn owns(&self, tap: u64, session: &str) -> bool { lock(&self.0.taps).get(&tap).is_some_and(|t| t.scope.contains(session)) }

    /// Tira o cliente e devolve as sessões que ainda eram dele, para quem sai soltá-las.
    pub fn untap(&self, tap: u64) -> Vec<String> { lock(&self.0.taps).remove(&tap).map(|t| t.scope.into_iter().collect()).unwrap_or_default() }

    #[cfg(test)]
    pub(in crate::browser) fn test() -> (Port, std::io::PipeReader) {
        let (wire, reader) = tests::wire();
        (Port(wire), reader)
    }

    /// Chromium de verdade num perfil descartável, sem a interface: os eventos dela são descartados.
    #[cfg(test)]
    pub(in crate::browser) fn launch(profile: &Path) -> (Port, Child) {
        let launched = launch::spawn(launch::find().unwrap(), profile, 1.0, true, false).unwrap();
        let wire = Wire::new(launched.writer, None, None);
        // O processo fica com o teste; o fim dele não vai ao diário de quem roda.
        wire.asked.store(true, Ordering::SeqCst);
        let (events, received) = async_channel::unbounded();
        std::mem::forget(received);
        let reading = wire.clone();
        std::thread::spawn(move || read(launched.reader, &reading, &events));
        (Port(wire), launched.child)
    }

    /// Mensagem como se viesse do Chromium; devolve o que seguiria para a interface.
    #[cfg(test)]
    pub(in crate::browser) fn inject(&self, message: Value) -> Option<Value> {
        let (events, received) = async_channel::unbounded();
        route(message, &self.0, &events);
        received.try_recv().ok()
    }
}

/// Comandos que o app escreveu no pipe de teste; espera todos os donos do pipe soltarem o Chromium de teste.
#[cfg(test)]
pub(in crate::browser) fn written(reader: std::io::PipeReader) -> Vec<Value> {
    let mut all = Vec::new();
    std::io::Read::read_to_end(&mut { reader }, &mut all).unwrap();
    all.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| serde_json::from_slice(p).unwrap()).collect()
}

/// Uma sessão CDP num alvo, com a mesma forma do `cdp::Cdp` do WebView2. Cair a sessão a desliga do alvo.
pub struct Session {
    browser: Rc<Browser>,
    id: String,
    /// O motor do painel e o controlador do hangar-preview dividem esta sessão: aqui um sabe o tamanho que o outro pôs.
    pub viewport: Viewport,
}

/// Um dono por vez para o tamanho da página: o painel, ou o layout pedido pelo agente enquanto ele valer.
#[derive(Default)]
pub struct Viewport {
    /// Largura, altura e densidade que o painel aplicou por último.
    pub panel: Cell<Option<(u32, u32, f32)>>,
    /// Layout pedido (`mobile`, `<l> <a>`) em vigor: o painel não aplica o dele.
    pub held: Cell<bool>,
}

impl Session {
    #[cfg(test)]
    pub(crate) fn contract_peer(id: &str) -> (Rc<Self>, std::io::PipeReader) {
        let (wire, reader) = tests::wire();
        let browser = Rc::new(Browser {
            wire, kind: Kind::Panel, scale: 1.0, is_shell: true, is_fluid: false, logins: RefCell::default(), handlers: RefCell::default(), watchers: RefCell::default(),
            initial: RefCell::default(), owned: RefCell::default(), crashed: RefCell::default(),
            ready: RefCell::default(), ardia_sync: RefCell::default(), version: RefCell::new(Value::Null), auto_sessions: RefCell::default(),
            proxied: RefCell::default(), downloads: RefCell::new(Downloads::new()), mic_origins: RefCell::default(), _drain: RefCell::default(),
        });
        (Rc::new(Self { browser, id: id.into(), viewport: Viewport::default() }), reader)
    }

    #[cfg(test)]
    pub(crate) fn contract_event(&self, method: &str, params: Value) {
        let (events, received) = async_channel::unbounded();
        route(json!({"method": method, "sessionId": self.id, "params": params}), &self.browser.wire, &events);
        while let Ok(message) = received.try_recv() { self.browser.dispatch(message); }
    }

    /// Evento do navegador inteiro (sem sessão), como se viesse do Chromium.
    #[cfg(test)]
    pub(crate) fn contract_browser_event(&self, method: &str, params: Value) {
        let (events, received) = async_channel::unbounded();
        route(json!({"method": method, "params": params}), &self.browser.wire, &events);
        while let Ok(message) = received.try_recv() { self.browser.dispatch(message); }
    }

    /// Responde, como o Chromium, o comando mais antigo ainda sem resposta.
    #[cfg(test)]
    pub(crate) fn contract_answer(&self, result: Value) {
        let id = lock(&self.browser.wire.pending).keys().min().copied().expect("nenhum comando esperando resposta");
        let (events, _received) = async_channel::unbounded();
        route(json!({"id": id, "result": result}), &self.browser.wire, &events);
    }

    /// Outra sessão no mesmo Chromium.
    #[cfg(test)]
    pub(crate) fn contract_sibling(&self, id: &str) -> Rc<Self> {
        Rc::new(Self { browser: self.browser.clone(), id: id.into(), viewport: Viewport::default() })
    }

    /// Esta sessão está no alvo `target`, como depois do `attachToTarget`.
    #[cfg(test)]
    pub(crate) fn contract_target(&self, target: &str) {
        self.browser.downloads.borrow_mut().sessions.insert(self.id.clone(), target.to_owned());
    }

    /// Liga uma sessão CDP ao alvo, sem travar a interface.
    pub fn attach_async(browser: &Rc<Browser>, target: &str) -> impl Future<Output = Result<Session, String>> + use<> {
        let (call, browser) = (browser.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true})), browser.clone());
        let target = target.to_owned();
        async move {
            let id = call.await?["sessionId"].as_str().ok_or("attachToTarget sem sessionId")?.to_owned();
            browser.downloads.borrow_mut().sessions.insert(id.clone(), target);
            Ok(Session { browser, id, viewport: Viewport::default() })
        }
    }

    pub fn id(&self) -> &str { &self.id }
    pub fn browser(&self) -> &Rc<Browser> { &self.browser }

    /// O alvo caiu ou a sessão se soltou: as chamadas em curso e as seguintes recebem erro em vez de esperar para sempre.
    pub fn fail_pending(&self) {
        lock(&self.browser.wire.fallen).insert(self.id.clone());
        self.browser.wire.fail(&self.id);
    }

    pub fn call(&self, method: &str, params: Value) -> impl Future<Output = Reply> + use<> {
        self.browser.call(Some(&self.id), method, params)
    }

    pub fn on(&self, event: &str, f: impl FnMut(Value) + 'static) -> Result<(), String> {
        self.browser.on(&self.id, event, f);
        Ok(())
    }

    /// Evento do navegador inteiro, ouvido enquanto esta sessão existir.
    pub fn watch(&self, event: &str, f: impl FnMut(Value) + 'static) { self.browser.watch(&self.id, event, f); }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.browser.forget(&self.id);
        drop(self.browser.call(None, "Target.detachFromTarget", json!({"sessionId": self.id})));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    pub(super) fn wire() -> (Arc<Wire>, std::io::PipeReader) {
        let (reader, writer) = std::io::pipe().unwrap();
        (Wire::new(writer, None, None), reader)
    }

    #[test]
    fn retire_after_a_real_death_leaves_it_for_the_diary() {
        let (dead, _r) = wire();
        let _ = dead.gone.set("morreu sozinho".into());
        assert!(!dead.retire("doente"));
        assert!(!dead.asked.load(Ordering::SeqCst), "a queda de verdade ainda vai ao diário");
        let (alive, _r) = wire();
        assert!(alive.retire("doente"));
        assert!(alive.asked.load(Ordering::SeqCst));
        assert!(alive.gone.get().unwrap().ends_with("doente"));
    }

    #[test]
    fn messages_are_nul_terminated_and_carry_the_session() {
        let (wire, reader) = wire();
        wire.send(Some("S1"), "Page.enable", json!({}), None);
        wire.send(None, "Browser.getVersion", json!({}), None);
        drop(wire);
        let mut all = Vec::new();
        std::io::Read::read_to_end(&mut { reader }, &mut all).unwrap();
        let parts: Vec<Value> = all.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| serde_json::from_slice(p).unwrap()).collect();
        assert_eq!(parts[0], json!({"id": 1, "method": "Page.enable", "params": {}, "sessionId": "S1"}));
        assert_eq!(parts[1], json!({"id": 2, "method": "Browser.getVersion", "params": {}}));
    }

    #[test]
    fn replies_resolve_by_id_and_errors_keep_the_cdp_text() {
        let (wire, _reader) = wire();
        let (events, received) = async_channel::unbounded();
        let (tx, rx) = mpsc::channel();
        let ok = tx.clone();
        wire.send(None, "A", json!({}), Some(Box::new(move |r| ok.send(r).unwrap())));
        wire.send(None, "B", json!({}), Some(Box::new(move |r| tx.send(r).unwrap())));
        route(json!({"id": 2, "error": {"code": -32000, "message": "No node with given id found"}}), &wire, &events);
        route(json!({"id": 1, "result": {"v": 1}}), &wire, &events);
        assert_eq!(rx.recv().unwrap(), Err("No node with given id found".into()));
        assert_eq!(rx.recv().unwrap(), Ok(json!({"v": 1})));
        route(json!({"method": "Page.frameNavigated", "sessionId": "S", "params": {}}), &wire, &events);
        assert_eq!(received.try_recv().unwrap()["method"], "Page.frameNavigated");
    }

    #[test]
    fn a_late_reply_to_an_abandoned_call_never_reaches_the_next_one() {
        let (wire, _reader) = wire();
        let (events, _received) = async_channel::unbounded();
        let (stuck, abandoned) = futures::channel::oneshot::channel::<Reply>();
        wire.send(None, "Input.dispatchMouseEvent", json!({}), Some(Box::new(move |r| { let _ = stuck.send(r); })));
        // O teto do verbo largou a espera.
        drop(abandoned);
        let (tx, rx) = mpsc::channel();
        wire.send(None, "Page.getNavigationHistory", json!({}), Some(Box::new(move |r| tx.send(r).unwrap())));
        route(json!({"id": 1, "result": {"atrasada": true}}), &wire, &events);
        assert!(rx.try_recv().is_err(), "a resposta atrasada não vira a do verbo seguinte");
        route(json!({"id": 2, "result": {"currentIndex": 0}}), &wire, &events);
        assert_eq!(rx.try_recv().unwrap(), Ok(json!({"currentIndex": 0})));
        assert!(lock(&wire.pending).is_empty());
    }

    fn ardia_wire(cx: &::gpui::TestAppContext) -> (Arc<Wire>, std::io::PipeReader) {
        let (reader, writer) = std::io::pipe().unwrap();
        (Wire::new(writer, None, Some(cx.executor())), reader)
    }

    fn ids(wire: &Wire) -> Vec<u64> {
        let mut ids: Vec<u64> = lock(&wire.pending).keys().copied().collect();
        ids.sort();
        ids
    }

    #[::gpui::test]
    fn an_unanswered_screenshot_is_sent_again_and_the_first_reply_wins(cx: &mut ::gpui::TestAppContext) {
        let (wire, _reader) = ardia_wire(cx);
        let (events, _received) = async_channel::unbounded();
        let shot = cx.executor().spawn(wire.request(Some("S"), "Page.captureScreenshot", json!({"format": "png"})));
        let other = cx.executor().spawn(wire.request(Some("S"), "Runtime.evaluate", json!({})));
        cx.run_until_parked();
        assert_eq!(ids(&wire), [1, 2]);
        cx.executor().advance_clock(SHOT_RESEND);
        cx.run_until_parked();
        assert_eq!(ids(&wire), [1, 2, 3], "só o print sai de novo");
        route(json!({"id": 3, "result": {"data": "x"}}), &wire, &events);
        cx.run_until_parked();
        assert_eq!(shot.now_or_never(), Some(Ok(json!({"data": "x"}))));
        cx.executor().advance_clock(SHOT_RESEND * 2u32.pow(SHOT_RESENDS));
        cx.run_until_parked();
        assert_eq!(ids(&wire), [2], "respondido, não sai mais e solta o pedido sem resposta");
        route(json!({"id": 1, "result": {"data": "tarde"}}), &wire, &events);
        drop(other);
    }

    #[::gpui::test]
    fn a_client_that_left_gets_no_new_screenshot(cx: &mut ::gpui::TestAppContext) {
        let (wire, _reader) = ardia_wire(cx);
        let port = Port(wire.clone());
        let tap = port.tap(async_channel::unbounded().0);
        port.adopt(tap, "S");
        let _shot = cx.executor().spawn(port.call(Some("S"), SHOT, json!({})));
        cx.run_until_parked();
        cx.executor().advance_clock(SHOT_RESEND);
        cx.run_until_parked();
        assert_eq!(ids(&wire), [1, 2], "ligado, o print é reenviado");
        port.untap(tap);
        cx.executor().advance_clock(SHOT_RESEND * 2);
        cx.run_until_parked();
        assert!(ids(&wire).is_empty(), "sem reenvio e sem pedido preso");
    }

    #[::gpui::test]
    fn a_page_that_never_answers_gets_a_bounded_number_of_screenshots(cx: &mut ::gpui::TestAppContext) {
        let (wire, _reader) = ardia_wire(cx);
        let shot = cx.executor().spawn(wire.request(Some("S"), "Page.captureScreenshot", json!({})));
        for n in 0..SHOT_RESENDS + 3 {
            cx.run_until_parked();
            cx.executor().advance_clock(SHOT_RESEND * 2u32.pow(n));
        }
        cx.run_until_parked();
        assert_eq!(ids(&wire).len() as u32, 1 + SHOT_RESENDS);
        wire.fail("S");
        cx.run_until_parked();
        assert_eq!(shot.now_or_never(), Some(Err("a pagina fechou".into())));
        let abandoned = wire.request(Some("S"), SHOT, json!({}));
        assert_eq!(ids(&wire).len(), 1);
        drop(abandoned);
        assert!(ids(&wire).is_empty(), "quem desiste não deixa pedido para trás");
        let late = cx.executor().spawn(wire.request(Some("S"), SHOT, json!({})));
        for n in 0..SHOT_RESENDS {
            cx.run_until_parked();
            cx.executor().advance_clock(SHOT_RESEND * 2u32.pow(n));
        }
        cx.run_until_parked();
        assert_eq!(ids(&wire).len() as u32, 1 + SHOT_RESENDS);
        drop(late);
        cx.run_until_parked();
        assert!(ids(&wire).is_empty(), "nem depois do último reenvio");
    }

    #[test]
    fn a_dropped_session_fails_only_its_own_calls() {
        let (wire, _reader) = wire();
        let (tx, rx) = mpsc::channel();
        for s in [Some("S"), Some("T"), None] {
            let tx = tx.clone();
            wire.send(s, "A", json!({}), Some(Box::new(move |r| tx.send((s, r)).unwrap())));
        }
        wire.fail("S");
        assert_eq!(rx.try_recv().unwrap(), (Some("S"), Err("a pagina fechou".into())));
        assert!(rx.try_recv().is_err());
        assert_eq!(lock(&wire.pending).len(), 2);
    }

    #[test]
    fn a_dead_chromium_fails_the_waiters_and_every_later_call_with_how_it_exited() {
        let child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let (_theirs, writer) = std::io::pipe().unwrap();
        let wire = Wire::new(writer, Some(child), None);
        // Sem ir ao diário de verdade de quem roda o teste.
        wire.asked.store(true, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let waiting = tx.clone();
        wire.send(None, "Runtime.evaluate", json!({}), Some(Box::new(move |r| waiting.send(r).unwrap())));
        // O fd 4 do "Chromium": fecha quando ele morre.
        let (from_chromium, chromium_end) = std::io::pipe().unwrap();
        let (reading, (events, _received)) = (wire.clone(), async_channel::unbounded());
        let reader = std::thread::spawn(move || read(from_chromium, &reading, &events));
        assert!(wire.alive());
        // SAFETY: sinal para o filho que este teste criou.
        unsafe { libc::kill(pid, libc::SIGKILL); }
        drop(chromium_end);
        let reply = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap_err();
        assert_eq!(reply, format!("{EXITED}: o Chromium fechou (sinal 9)"));
        reader.join().unwrap();
        assert!(!wire.alive());
        assert!(lock(&wire.child).is_none(), "recolhido, sem zumbi");
        wire.send(None, "Browser.getVersion", json!({}), Some(Box::new(move |r| tx.send(r).unwrap())));
        assert_eq!(rx.try_recv().unwrap(), Err(reply), "na hora, sem escrever no pipe");
        assert!(lock(&wire.pending).is_empty());
    }

    #[test]
    fn the_crash_tail_keeps_the_signal_line_and_drops_frames_and_registers() {
        let log = "[1013/152052:INFO:CONSOLE:782] \"[HMR] connected\"\nReceived signal 11 SEGV_MAPERR 000000000000\n#0 0x55 (x+0x4)\n#1 0x56 (x+0x5)\n  r8: 00 r9: 40\n[end of stack trace]\n";
        assert_eq!(crash_tail(log), "[1013/152052:INFO:CONSOLE:782] \"[HMR] connected\" | Received signal 11 SEGV_MAPERR 000000000000 | [end of stack trace]");
    }

    /// Prova do modo página: fundo transparente chega ao quadro PNG do screencast com alfa 0.
    #[test]
    #[ignore = "sobe o Chromium da máquina"]
    fn page_mode_png_frames_keep_the_transparent_background() {
        let bin = launch::find_for(false).unwrap();
        let profile = std::env::temp_dir().join(format!("hangar-page-proof-{}", std::process::id()));
        let launched = launch::spawn(bin, &profile, 1.0, false, false).unwrap();
        let wire = Wire::new(launched.writer, None, None);
        wire.asked.store(true, Ordering::SeqCst);
        let (events, _received) = async_channel::unbounded();
        let reading = wire.clone();
        std::thread::spawn(move || read(launched.reader, &reading, &events));
        let call = |session: Option<&str>, method: &str, params: Value| -> Value {
            let (tx, rx) = mpsc::channel();
            wire.send(session, method, params, Some(Box::new(move |r| { let _ = tx.send(r); })));
            rx.recv_timeout(Duration::from_secs(15)).unwrap().unwrap_or_else(|e| panic!("{method}: {e}"))
        };
        let context = call(None, "Target.createBrowserContext", json!({"disposeOnDetach": true}))["browserContextId"].as_str().unwrap().to_owned();
        let target = call(None, "Target.createTarget", json!({"url": "about:blank", "newWindow": true, "browserContextId": context}))["targetId"]
            .as_str().unwrap().to_owned();
        let session = call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true}))["sessionId"].as_str().unwrap().to_owned();
        let s = Some(session.as_str());
        let window = call(None, "Browser.getWindowForTarget", json!({"targetId": target}))["windowId"].as_i64().unwrap();
        call(s, "Page.enable", json!({}));
        call(s, "Emulation.setDefaultBackgroundColorOverride", json!({"color": {"r": 0, "g": 0, "b": 0, "a": 0}}));
        call(None, "Browser.setWindowBounds", json!({"windowId": window, "bounds": {"width": 400, "height": 300}}));
        let frame = call(s, "Page.getFrameTree", json!({}))["frameTree"]["frame"]["id"].as_str().unwrap().to_owned();
        let html = r#"<style>html,body{margin:0;background:transparent}</style>
            <div style="position:absolute;left:50px;top:50px;width:100px;height:100px;background:rgb(255,0,0)"></div>"#;
        call(s, "Page.setDocumentContent", json!({"frameId": frame, "html": html}));
        let decode = |data: &str| {
            let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).unwrap();
            image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap().into_rgba8()
        };
        let shot = decode(call(s, "Page.captureScreenshot", json!({"format": "png"}))["data"].as_str().unwrap());
        eprintln!("captureScreenshot {:?}: canto {:?}, caixa {:?}", shot.dimensions(), shot.get_pixel(5, 5), shot.get_pixel(100, 100));
        let (tx, rx) = mpsc::channel();
        lock(&wire.sinks).insert(session.clone(), Box::new(move |p: Value| { let _ = tx.send(p["data"].as_str().unwrap_or("").to_owned()); }));
        call(s, "Page.startScreencast", json!({"format": "png", "maxWidth": 400, "maxHeight": 300, "everyNthFrame": 1}));
        let pixels = decode(&rx.recv_timeout(Duration::from_secs(15)).unwrap());
        eprintln!("screencast {:?}: canto {:?}, caixa {:?}", pixels.dimensions(), pixels.get_pixel(5, 5), pixels.get_pixel(100, 100));
        drop(call(None, "Target.disposeBrowserContext", json!({"browserContextId": context})));
        wire.send(None, "Browser.close", json!({}), None);
        let _ = std::fs::remove_dir_all(&profile);
        assert_eq!(pixels.get_pixel(5, 5)[3], 0, "fundo deveria ser transparente");
        assert_eq!(pixels.get_pixel(100, 100).0, [255, 0, 0, 255], "caixa deveria ser opaca");
    }

    thread_local! { static DIARY: RefCell<Vec<String>> = RefCell::default(); }

    fn diary(line: &str) { DIARY.with(|d| d.borrow_mut().push(line.to_owned())); }

    type Got = Rc<RefCell<Vec<model::Download>>>;

    /// As abas A (alvo TA, sessão SA, já mostrando uma página) e B (TB, SB, num contexto CTX) no mesmo Chromium.
    struct Tabs { a: Rc<Session>, b: Rc<Session>, reader: std::io::PipeReader, got_a: Got, got_b: Got, dest: PathBuf, staging: PathBuf, _dir: tempfile::TempDir }

    fn tabs() -> Tabs {
        let (a, reader) = Session::contract_peer("SA");
        let b = a.contract_sibling("SB");
        a.contract_target("TA");
        b.contract_target("TB");
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("Downloads");
        let staging = dest.join(".hangar-baixando");
        std::fs::create_dir_all(&staging).unwrap();
        a.browser().contract_downloads(dest.clone(), staging.clone(), diary);
        let (got_a, got_b): (Got, Got) = (Rc::default(), Rc::default());
        let g = got_a.clone();
        a.browser().take_downloads("TA", None, move |d| g.borrow_mut().push(d));
        let g = got_b.clone();
        a.browser().take_downloads("TB", Some("CTX"), move |d| g.borrow_mut().push(d));
        a.contract_event("Page.frameNavigated", json!({"frame": {"id": "TA", "url": "https://site.test/"}}));
        b.contract_event("Page.frameNavigated", json!({"frame": {"id": "TB", "url": "https://outro.test/"}}));
        Tabs { a, b, reader, got_a, got_b, dest, staging, _dir: dir }
    }

    impl Tabs {
        /// A página da sessão `session` começa o download `guid` (aviso da página e do navegador, nessa ordem).
        fn begin(&self, session: &Session, frame: &str, guid: &str, name: &str) {
            let params = json!({"frameId": frame, "guid": guid, "url": format!("https://site.test/{guid}"), "suggestedFilename": name});
            session.contract_event("Page.downloadWillBegin", params.clone());
            session.contract_browser_event("Browser.downloadWillBegin", params);
        }

        fn progress(&self, guid: &str, received: u64, total: u64, state: &str) {
            self.a.contract_browser_event("Browser.downloadProgress", json!({"guid": guid, "totalBytes": total, "receivedBytes": received, "state": state}));
        }

        fn last_a(&self) -> Option<model::Download> { self.got_a.borrow().last().cloned() }

        /// O que o app mandou ao Chromium.
        fn sent(self) -> Vec<Value> {
            let Tabs { a, b, reader, .. } = self;
            drop((a, b));
            written(reader)
        }
    }

    #[test]
    fn a_download_reaches_only_the_tab_whose_page_began_it() {
        let t = tabs();
        t.begin(&t.a, "TA", "g1", "nota.pdf");
        assert_eq!(t.last_a().map(|d| (d.guid, d.received, d.state)), Some(("g1".into(), 0, model::DownloadState::InProgress)));
        t.progress("g1", 4, 10, "inProgress");
        let last = t.last_a().unwrap();
        assert_eq!((last.received, last.total, last.file.as_str(), last.state), (4, Some(10), "nota.pdf", model::DownloadState::InProgress));
        assert!(t.got_b.borrow().is_empty(), "a outra aba não vê o download");
    }

    #[test]
    fn a_blank_page_opened_by_a_tab_hands_its_download_to_the_tab_and_closes() {
        let t = tabs();
        // Link `_blank` que vira download antes de a aba nova ser adotada: só o `Browser.downloadWillBegin` chega.
        t.a.contract_browser_event("Target.targetCreated", json!({"targetInfo": {"targetId": "T2", "type": "page", "openerId": "TA", "url": ""}}));
        t.a.contract_browser_event("Browser.downloadWillBegin", json!({"frameId": "T2", "guid": "g2", "url": "https://site.test/a.zip", "suggestedFilename": "a.zip"}));
        assert_eq!(t.last_a().map(|d| d.guid), Some("g2".into()));
        // A mesma coisa com a aba nova já adotada, ainda sem documento.
        t.a.contract_browser_event("Target.targetCreated", json!({"targetInfo": {"targetId": "T3", "type": "page", "openerId": "TA", "url": ""}}));
        let new_tab = t.a.contract_sibling("S3");
        new_tab.contract_target("T3");
        let got_new: Got = Rc::default();
        let g = got_new.clone();
        t.a.browser().take_downloads("T3", None, move |d| g.borrow_mut().push(d));
        t.begin(&new_tab, "T3", "g3", "b.zip");
        assert_eq!(t.last_a().map(|d| d.guid), Some("g3".into()));
        assert!(got_new.borrow().is_empty());
        drop(new_tab);
        let sent = t.sent();
        for empty in ["T2", "T3"] {
            assert!(sent.iter().any(|m| m["method"] == "Target.closeTarget" && m["params"]["targetId"] == empty), "{empty} fecha: {sent:?}");
        }
    }

    #[test]
    fn a_completed_download_moves_to_downloads_with_a_clean_unique_name() {
        let t = tabs();
        std::fs::write(t.dest.join("nota.pdf"), "antigo").unwrap();
        std::fs::write(t.staging.join("g4"), "novo").unwrap();
        t.begin(&t.a, "TA", "g4", "../nota.pdf");
        t.progress("g4", 4, 4, "completed");
        let target = t.dest.join("nota (1).pdf");
        assert_eq!(t.last_a().map(|d| d.state), Some(model::DownloadState::Completed { path: target.clone() }));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "novo");
        assert_eq!(std::fs::read_to_string(t.dest.join("nota.pdf")).unwrap(), "antigo");
        assert!(!t.staging.join("g4").exists());
    }

    #[test]
    fn a_canceled_download_leaves_nothing_in_the_staging_folder() {
        let t = tabs();
        std::fs::write(t.staging.join("g5"), "meio").unwrap();
        t.begin(&t.a, "TA", "g5", "c.iso");
        t.progress("g5", 2, 9, "canceled");
        assert_eq!(t.last_a().map(|d| d.state), Some(model::DownloadState::Canceled));
        assert!(!t.staging.join("g5").exists());
    }

    #[test]
    fn a_download_without_a_tab_is_canceled_once_and_goes_to_the_diary() {
        let t = tabs();
        // A página da conversa aberta por endereço: no perfil do painel, sem aba dona.
        let page = t.a.contract_sibling("SP");
        page.contract_target("TP");
        t.begin(&page, "TP", "g6", "y.bin");
        t.progress("g6", 0, 9, "inProgress");
        t.progress("g6", 1, 9, "inProgress");
        assert!(t.got_a.borrow().is_empty() && t.got_b.borrow().is_empty());
        assert!(DIARY.with(|d| d.borrow().iter().any(|l| l.contains("g6"))), "vai ao diário");
        drop(page);
        let sent = t.sent();
        let cancels: Vec<&Value> = sent.iter().filter(|m| m["method"] == "Browser.cancelDownload").collect();
        assert_eq!(cancels.len(), 1, "cancelado uma vez: {sent:?}");
        assert_eq!(cancels[0]["params"]["guid"], "g6");
    }

    /// Iframe (até de outro site, que o `Browser.downloadWillBegin` só traz pelo quadro) baixa para a aba onde está; a
    /// troca de processo do quadro (`swap`) não o tira da aba.
    #[test]
    fn a_download_in_an_iframe_goes_to_the_tab_that_holds_it() {
        let t = tabs();
        t.b.contract_event("Page.frameAttached", json!({"frameId": "IF1", "parentFrameId": "TB"}));
        t.b.contract_event("Page.frameDetached", json!({"frameId": "IF1", "reason": "swap"}));
        t.b.contract_browser_event("Browser.downloadWillBegin", json!({"frameId": "IF1", "guid": "g14", "url": "https://outro.test/x.pdf", "suggestedFilename": "x.pdf"}));
        t.progress("g14", 1, 9, "inProgress");
        let got: Vec<(String, model::DownloadState)> = t.got_b.borrow().iter().map(|d| (d.guid.clone(), d.state.clone())).collect();
        assert_eq!(got, [("g14".to_owned(), model::DownloadState::InProgress), ("g14".to_owned(), model::DownloadState::InProgress)]);
        assert!(t.got_a.borrow().is_empty());
        // Quadro que saiu de vez, ou que a aba mostrou ao navegar, segue a mesma regra.
        t.b.contract_event("Page.frameDetached", json!({"frameId": "IF1", "reason": "remove"}));
        t.a.contract_event("Page.frameNavigated", json!({"frame": {"id": "IF2", "parentId": "TA", "url": "https://outro.test/"}}));
        t.a.contract_browser_event("Browser.downloadWillBegin", json!({"frameId": "IF2", "guid": "g15", "url": "https://outro.test/y.pdf", "suggestedFilename": "y.pdf"}));
        assert_eq!(t.last_a().map(|d| d.guid), Some("g15".into()));
        t.b.contract_browser_event("Browser.downloadWillBegin", json!({"frameId": "IF1", "guid": "g16", "url": "https://outro.test/z.pdf", "suggestedFilename": "z.pdf"}));
        assert!(t.got_b.borrow().iter().all(|d| d.guid != "g16"), "o quadro removido não tem mais dona");
        // A mesma página continua sem ser "mostrada" por causa do iframe: o quadro filho não marca a aba.
        assert!(!t.a.browser().downloads.borrow().shown.contains("IF2"));
    }

    /// O Chromium fechou no meio: o download em curso vira falha na aba, e o arquivo de preparo sai.
    #[test]
    fn a_download_in_progress_fails_when_the_chromium_closes() {
        let t = tabs();
        std::fs::write(t.staging.join("g17"), "meio").unwrap();
        t.begin(&t.a, "TA", "g17", "grande.iso");
        t.progress("g17", 3, 9, "inProgress");
        t.a.browser().closed();
        assert_eq!(t.last_a().map(|d| (d.received, d.state)), Some((3, model::DownloadState::Failed { reason: "o navegador fechou".into() })));
        assert!(!t.staging.join("g17").exists());
        assert!(t.a.browser().downloads.borrow().active.is_empty());
        assert!(DIARY.with(|d| d.borrow().iter().any(|l| l.contains("g17"))), "vai ao diário");
    }

    #[test]
    fn the_panel_cancels_in_the_tab_context() {
        let t = tabs();
        t.begin(&t.b, "TB", "g7", "d.bin");
        drop(t.b.browser().cancel_download("g7"));
        let sent = t.sent();
        assert!(sent.iter().any(|m| m["method"] == "Browser.cancelDownload" && m["params"] == json!({"guid": "g7", "browserContextId": "CTX"})), "{sent:?}");
    }

    #[test]
    fn a_tab_that_closes_mid_download_still_gets_the_end() {
        let t = tabs();
        std::fs::write(t.staging.join("g8"), "inteiro").unwrap();
        t.begin(&t.a, "TA", "g8", "e.zip");
        // A aba fechou (o motor solta a dona): o andamento e o fim seguem para o canal guardado no início.
        t.a.browser().drop_downloads("TA");
        t.progress("g8", 3, 7, "inProgress");
        assert_eq!(t.last_a().map(|d| (d.received, d.state)), Some((3, model::DownloadState::InProgress)));
        t.progress("g8", 7, 7, "completed");
        let target = t.dest.join("e.zip");
        assert_eq!(t.last_a().map(|d| d.state), Some(model::DownloadState::Completed { path: target.clone() }));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "inteiro");
        // Download novo de uma aba que já saiu não tem dona.
        t.begin(&t.a, "TA", "g9", "f.zip");
        assert_ne!(t.last_a().map(|d| d.guid), Some("g9".into()));
    }

    #[test]
    fn cancel_after_the_tab_closed_keeps_its_context() {
        let t = tabs();
        t.begin(&t.b, "TB", "g10", "d.bin");
        t.b.browser().drop_downloads("TB");
        drop(t.b.browser().cancel_download("g10"));
        let sent = t.sent();
        assert!(sent.iter().any(|m| m["method"] == "Browser.cancelDownload" && m["params"] == json!({"guid": "g10", "browserContextId": "CTX"})), "{sent:?}");
    }

    #[test]
    fn only_the_panel_with_a_staging_folder_downloads() {
        assert!(Kind::Panel.downloads() && !Kind::Pages.downloads());
        assert_eq!(download_behavior(None, false, None), json!({"behavior": "deny"}));
        assert_eq!(download_behavior(None, true, None), json!({"behavior": "deny", "eventsEnabled": true}), "o painel ainda ouve o negado");
        assert_eq!(download_behavior(Some("/d/.hangar-baixando"), true, Some("C")),
            json!({"behavior": "allowAndName", "downloadPath": "/d/.hangar-baixando", "eventsEnabled": true, "browserContextId": "C"}));
    }

    fn missing() -> Result<(PathBuf, PathBuf), String> { Err("sem pasta de preparo dos downloads (disco cheio)".into()) }

    fn back() -> Result<(PathBuf, PathBuf), String> { Ok((PathBuf::from("/d"), PathBuf::from("/d/.hangar-baixando/1"))) }

    #[test]
    fn without_a_staging_folder_the_tab_sees_the_failure_and_the_folder_is_sought_again() {
        let t = tabs();
        t.a.browser().contract_no_staging(missing, diary);
        t.begin(&t.a, "TA", "g11", "nota.pdf");
        let got: Vec<(String, model::DownloadState)> = t.got_a.borrow().iter().map(|d| (d.guid.clone(), d.state.clone())).collect();
        assert_eq!(got, [("g11".to_owned(), model::DownloadState::Failed { reason: "sem pasta de preparo dos downloads (disco cheio)".into() })],
            "uma linha só, dos dois avisos");
        assert!(DIARY.with(|d| d.borrow().iter().any(|l| l.contains("g11"))), "vai ao diário");
        t.progress("g11", 0, 0, "canceled");
        assert_eq!(t.got_a.borrow().len(), 1, "o fim do negado não vira outra linha");
        // A pasta voltou: este ainda falha (o Chromium já o negou), e o próximo baixa nela.
        t.a.browser().contract_no_staging(back, diary);
        t.begin(&t.a, "TA", "g12", "b.pdf");
        assert!(matches!(t.last_a().map(|d| d.state), Some(model::DownloadState::Failed { .. })));
        t.begin(&t.a, "TA", "g13", "c.pdf");
        assert_eq!(t.last_a().map(|d| (d.guid, d.state)), Some(("g13".into(), model::DownloadState::InProgress)));
        let sent = t.sent();
        assert!(sent.iter().any(|m| m["method"] == "Browser.setDownloadBehavior"
            && m["params"] == json!({"behavior": "allowAndName", "downloadPath": "/d/.hangar-baixando/1", "eventsEnabled": true})), "{sent:?}");
    }

    #[test]
    fn frames_with_an_owner_skip_the_interface_and_wait_for_the_owner_to_ack() {
        let (wire, reader) = wire();
        let (events, received) = async_channel::unbounded();
        let (tx, rx) = mpsc::channel();
        lock(&wire.sinks).insert("P".into(), Box::new(move |p: Value| tx.send(p["data"].clone()).unwrap()));
        route(json!({"method": "Page.screencastFrame", "sessionId": "P", "params": {"data": "QQ==", "sessionId": 9}}), &wire, &events);
        route(json!({"method": "Page.screencastFrame", "sessionId": "V", "params": {"data": "Qg==", "sessionId": 3}}), &wire, &events);
        assert_eq!(rx.recv().unwrap(), "QQ==");
        // O quadro de outra sessão (o espectador do celular) segue para a interface, sem ack daqui.
        assert_eq!(received.try_recv().unwrap()["sessionId"], "V");
        drop(wire);
        let mut all = Vec::new();
        std::io::Read::read_to_end(&mut { reader }, &mut all).unwrap();
        assert!(all.is_empty(), "a confirmação é de quem desenha, não do pipe");
    }

    #[test]
    fn auto_attached_popup_gets_hangar_user_agent_before_resuming_and_detaches_on_release() {
        let (wire, reader) = wire();
        let browser = Browser {
            wire: wire.clone(), kind: Kind::Panel, scale: 1.0, is_shell: true, is_fluid: false, logins: RefCell::default(), handlers: RefCell::default(), watchers: RefCell::default(),
            initial: RefCell::default(), owned: RefCell::default(), crashed: RefCell::default(),
            ready: RefCell::default(), ardia_sync: RefCell::default(),
            version: RefCell::new(json!({
                "product": "HeadlessChrome/157.0.8103.78",
                "userAgent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/157.0.8103.78 Safari/537.36",
            })),
            auto_sessions: RefCell::default(), proxied: RefCell::default(), downloads: RefCell::new(Downloads::new()), mic_origins: RefCell::default(), _drain: RefCell::default(),
        };
        // Anexo manual (`waitingForDebugger: false`) não dispara override nem resume.
        browser.dispatch(json!({
            "method": "Target.attachedToTarget",
            "params": {"sessionId": "S-manual", "waitingForDebugger": false, "targetInfo": {"targetId": "T0", "type": "page"}},
        }));
        // Popup pausado pelo `Target.setAutoAttach`: recebe User-Agent Hangar e só depois é liberado.
        browser.dispatch(json!({
            "method": "Target.attachedToTarget",
            "params": {"sessionId": "S-pop", "waitingForDebugger": true, "targetInfo": {"targetId": "T1", "type": "page"}},
        }));
        browser.release_auto_session("T1");
        browser.release_auto_session("T1");
        // Popup que fecha antes da adoção limpa o mapa sem enviar detach.
        browser.dispatch(json!({
            "method": "Target.attachedToTarget",
            "params": {"sessionId": "S-gone", "waitingForDebugger": true, "targetInfo": {"targetId": "T2", "type": "page"}},
        }));
        browser.dispatch(json!({"method": "Target.targetDestroyed", "params": {"targetId": "T2"}}));
        browser.release_auto_session("T2");
        drop(browser);
        drop(wire);
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut { reader }, &mut raw).unwrap();
        let sent: Vec<Value> = raw.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| serde_json::from_slice(s).unwrap()).collect();
        let methods: Vec<(&str, Option<&str>)> = sent.iter().map(|m| (m["method"].as_str().unwrap(), m["sessionId"].as_str())).collect();
        assert_eq!(methods, [
            ("Emulation.setUserAgentOverride", Some("S-pop")),
            ("Runtime.runIfWaitingForDebugger", Some("S-pop")),
            ("Target.detachFromTarget", None),
            ("Emulation.setUserAgentOverride", Some("S-gone")),
            ("Runtime.runIfWaitingForDebugger", Some("S-gone")),
            ("Browser.close", None),
        ]);
        let ua = sent[0]["params"]["userAgent"].as_str().unwrap();
        assert!(!ua.contains("HeadlessChrome") && ua.contains(&format!("Hangar/{}", env!("CARGO_PKG_VERSION"))));
        assert_eq!(sent[2]["params"]["sessionId"], "S-pop");
    }

    #[test]
    fn loopback_cookies_are_excluded_from_cross_context_sync() {
        assert!(is_loopback_cookie(&json!({"domain": "localhost"})));
        assert!(is_loopback_cookie(&json!({"domain": ".localhost"})));
        assert!(is_loopback_cookie(&json!({"domain": "localhost."})));
        assert!(is_loopback_cookie(&json!({"url": "http://localhost:3000/"})));
        assert!(is_loopback_cookie(&json!({"url": "http://127.0.0.1:8765/"})));
        assert!(is_loopback_cookie(&json!({"url": "http://127.0.0.2:8765/"})));
        assert!(is_loopback_cookie(&json!({"url": "http://[::1]:5173/"})));
        assert!(is_loopback_cookie(&json!({"domain": "app.localhost"})));
        assert!(!is_loopback_cookie(&json!({"domain": ".google.com"})));
        assert!(!is_loopback_cookie(&json!({"url": "https://mail.google.com/"})));
        assert!(is_loopback_cookie(&json!({"url": "http://[::ffff:127.0.0.1]:3000/"})));
        assert!(is_loopback_cookie(&json!({"domain": "[::ffff:7f00:1]"})));
        assert!(is_loopback_cookie(&json!({"domain": "::ffff:127.0.0.5"})));
        assert!(!is_loopback_cookie(&json!({"domain": "[::ffff:8.8.8.8]"})));
    }
}
