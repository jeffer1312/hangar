//! O fluxo dos prints: o antes da página local antes da primeira edição, o depois no fim do turno, e o texto que volta
//! ao agente. O navegador é do servidor (trait `Browser`); aqui ficam o pendente, a ordem dos passos e a página local.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::store::{CompleteMeta, Pair, Store, ViewportMasks};

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// O navegador da sessão, como o servidor o alcança.
pub trait Browser: Send + Sync {
    /// Um verbo (`url`, `eval`, `goto`, `reload`, `shot <caminho>`); a resposta `erro: …` vem como `Err`.
    fn verb<'a>(&'a self, name: &'a str, verb: &'a str, args: &'a [String]) -> Fut<'a, Result<String, String>>;
    /// Portas em que processos da sessão escutam.
    fn session_ports<'a>(&'a self, name: &'a str) -> Fut<'a, Vec<u16>>;
    /// A lista de pares da sessão mudou.
    fn announce(&self, name: &str);
}

/// Trecho JS compartilhado que detecta indicadores visíveis de carregamento (skeletons, progressbars indeterminadas,
/// `aria-busy`) na viewport, ignorando o selo dev do Next.js (inclusive nós de texto em mutações `characterData`).
const LOADING_DETECT_JS: &str = "const devSel='#__next-build-watcher,[data-nextjs-toast],[data-next-badge-root],[data-next-badge],nextjs-portal',\
inDev=el=>{const n=el&&el.nodeType===1?el:el&&el.parentElement;return Boolean(n&&n.closest&&n.closest(devSel))},\
isRendered=el=>{if(!el||inDev(el))return false;const cs=getComputedStyle(el);\
if(cs.display==='none'||cs.visibility==='hidden'||parseFloat(cs.opacity||'1')<=0.01)return false;\
const r=el.getBoundingClientRect();return r.width>0&&r.height>0},\
isVis=el=>{if(!isRendered(el))return false;const r=el.getBoundingClientRect();\
return r.bottom>0&&r.right>0&&r.top<innerHeight&&r.left<innerWidth},\
loadCls=/(?:^|[\\s_-])(skeleton|shimmer|loading-placeholder)(?:$|[\\s_-])/i,\
hasLoading=()=>{const q=document.querySelectorAll('[aria-busy=\"true\"],[role=\"progressbar\"]:not([aria-valuenow]),[data-slot=\"skeleton\"],[data-loading=\"true\"],[data-state=\"loading\"],[data-skeleton],[class*=\"skeleton\" i],[class*=\"shimmer\" i],[class*=\"loading-placeholder\" i]');\
for(const el of q){if(!isVis(el))continue;\
if(el.matches('[aria-busy=\"true\"],[role=\"progressbar\"]:not([aria-valuenow]),[data-slot=\"skeleton\"],[data-loading=\"true\"],[data-state=\"loading\"],[data-skeleton]'))return true;\
const cls=typeof el.className==='string'?el.className:(el.getAttribute&&el.getAttribute('class'))||'';\
if(loadCls.test(cls))return true}return false},\
textLen=()=>(document.body&&document.body.innerText||'').trim().length";

/// A cópia em HTML da página (`assets/snapshot.js`); `__DEADLINE_MS__` é o tempo para embutir imagens e fontes.
const SNAPSHOT: &str = include_str!("../assets/snapshot.js");

/// O que a cópia em HTML mediu: a largura da janela em que a página foi vista.
#[derive(Clone, Copy, Debug, Default)]
struct Viewport { vw: u32 }

/// Para animações, transições, rolagem suave e o cursor piscando (inclusive nos shadow roots do Next.js para o selo
/// não mudar de largura entre a medição e o print), e devolve a rolagem, o tamanho da viewport, as caixas (com folga
/// para sombra) do selo flutuante de dev do Next.js (sem incluir diálogos de erro em tela cheia) para entrarem como
/// máscara automática na comparação, além do tamanho do texto visível e se há indicador de carregamento ativo.
const FREEZE: &str = "(()=>{const id='hangar-visual-freeze',\
css='*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important;scroll-behavior:auto!important}',\
freeze=(box,root)=>{if(!box||!root||root.getElementById(id))return;const s=document.createElement('style');s.id=id;s.textContent=css;box.appendChild(s)};\
const devSel='#__next-build-watcher,[data-nextjs-toast],[data-next-badge-root],[data-next-badge],nextjs-portal',\
inDev=el=>{const n=el&&el.nodeType===1?el:el&&el.parentElement;return Boolean(n&&n.closest&&n.closest(devSel))},\
isRendered=el=>{if(!el||inDev(el))return false;const cs=getComputedStyle(el);\
if(cs.display==='none'||cs.visibility==='hidden'||parseFloat(cs.opacity||'1')<=0.01)return false;\
const r=el.getBoundingClientRect();return r.width>0&&r.height>0},\
isVis=el=>{if(!isRendered(el))return false;const r=el.getBoundingClientRect();\
return r.bottom>0&&r.right>0&&r.top<innerHeight&&r.left<innerWidth},\
loadCls=/(?:^|[\\s_-])(skeleton|shimmer|loading-placeholder)(?:$|[\\s_-])/i,\
hasLoading=()=>{const q=document.querySelectorAll('[aria-busy=\"true\"],[role=\"progressbar\"]:not([aria-valuenow]),[data-slot=\"skeleton\"],[data-loading=\"true\"],[data-state=\"loading\"],[data-skeleton],[class*=\"skeleton\" i],[class*=\"shimmer\" i],[class*=\"loading-placeholder\" i]');\
for(const el of q){if(!isVis(el))continue;\
if(el.matches('[aria-busy=\"true\"],[role=\"progressbar\"]:not([aria-valuenow]),[data-slot=\"skeleton\"],[data-loading=\"true\"],[data-state=\"loading\"],[data-skeleton]'))return true;\
const cls=typeof el.className==='string'?el.className:(el.getAttribute&&el.getAttribute('class'))||'';\
if(loadCls.test(cls))return true}return false},\
textLen=()=>(document.body&&document.body.innerText||'').trim().length;\
const loading=hasLoading(),text_len=textLen();\
freeze(document.documentElement,document);\
const sel='#__next-build-watcher,[data-nextjs-toast],[data-next-badge-root],[data-next-badge]',pad=14,vw=innerWidth,vh=innerHeight,masks=[],\
add=el=>{const cs=getComputedStyle(el);if(cs.display==='none'||cs.visibility==='hidden')return;\
const r=el.getBoundingClientRect();if(r.width<=0||r.height<=0)return;\
const x=Math.max(0,r.left-pad),y=Math.max(0,r.top-pad),x2=Math.min(vw,r.right+pad),y2=Math.min(vh,r.bottom+pad);\
if(x2>x&&y2>y)masks.push([x,y,x2-x,y2-y])},\
pick=root=>{if(!root)return;for(const el of root.querySelectorAll(sel)){if(el.shadowRoot){freeze(el.shadowRoot,el.shadowRoot);\
for(const c of el.shadowRoot.querySelectorAll('*:not(style):not(script)'))add(c)}add(el)}};\
pick(document);for(const p of document.querySelectorAll('nextjs-portal')){freeze(p.shadowRoot,p.shadowRoot);pick(p.shadowRoot)}\
return JSON.stringify({x:scrollX,y:scrollY,vw,vh,masks,text_len,loading})})()";
/// Devolve à página as animações e o cursor depois do print (incluindo shadow roots do Next.js): ela continua sendo a da pessoa.
const UNFREEZE: &str = "(()=>{const id='hangar-visual-freeze',\
sel='#__next-build-watcher,[data-nextjs-toast],[data-next-badge-root],[data-next-badge]',\
drop=root=>root?.getElementById(id)?.remove(),\
walk=root=>{if(!root)return;drop(root);for(const el of root.querySelectorAll(sel))drop(el.shadowRoot)};\
walk(document);for(const p of document.querySelectorAll('nextjs-portal'))walk(p.shadowRoot)})()";

const DEFAULT_SETTLE_MS: u32 = 8_000;
const WAIT_FOR_SETTLE_MS: u32 = 10_000;
const QUIET_WINDOW_MS: u32 = 500;

/// Monta o script de estabilização: exige `document.readyState === 'complete'`, fontes carregadas (limitadas pelo
/// teto global `max_ms`), desaparecimento de skeletons/indicadores de carregamento na viewport, ausência de `fetch`/`XHR`
/// iniciados durante a espera ainda em voo, eventual `wait_for` (texto ou `css=seletor`, sem exigir interseção com a
/// viewport em `y=0`), conteúdo mínimo compatível com o `before` quando `wait_for` não foi informado, e uma janela
/// quieta sem mutações de DOM nem novos recursos de rede. Sem `rAF` (aba escondida não dispara quadros).
fn build_settle_js(wait_for: Option<&str>, min_text_len: usize, ignore_loading: bool, max_ms: u32) -> String {
    let wait_json = serde_json::to_string(&wait_for).unwrap_or_else(|_| "null".into());
    format!(
        "new Promise(resolve=>{{const start=Date.now(),maxMs={max_ms},quietMs={QUIET_WINDOW_MS},minText={min_text_len},\
ignoreLoading={ignore_loading},waitFor={wait_json};\
{LOADING_DETECT_JS};\
const matchesWait=()=>{{if(!waitFor)return true;if(waitFor.startsWith('css=')){{try{{return Array.from(document.querySelectorAll(waitFor.slice(4))).some(isRendered)}}catch{{return false}}}}\
return (document.body&&document.body.innerText||'').includes(waitFor)}};\
const docReady=()=>document.readyState==='complete';\
let lastChange=Date.now(),inFlight=0,readers=new Set(),resCount=(performance&&performance.getEntriesByType)?performance.getEntriesByType('resource').length:0,obs=null,done=false,hardTimer=null;\
const origFetch=window.fetch,origXhrSend=window.XMLHttpRequest&&XMLHttpRequest.prototype.send;\
if(typeof origFetch==='function'){{window.fetch=function(...a){{inFlight++;lastChange=Date.now();let dec=false;\
const drop=()=>{{if(!dec){{dec=true;inFlight=Math.max(0,inFlight-1);lastChange=Date.now()}}}};\
try{{const p=origFetch.apply(this,a);return Promise.resolve(p).then(res=>{{try{{const ct=(res&&res.headers&&res.headers.get('content-type'))||'';\
if(res&&res.body&&!ct.toLowerCase().includes('text/event-stream')&&typeof res.clone==='function'){{const clone=res.clone();\
if(clone.body&&typeof clone.body.getReader==='function'){{const r=clone.body.getReader();readers.add(r);\
const pump=()=>r.read().then(ch=>ch.done?undefined:pump());\
pump().catch(()=>{{}}).finally(()=>{{readers.delete(r);drop()}})}}else{{drop()}}}}else{{drop()}}}}catch{{drop()}}return res}},err=>{{drop();throw err}})}}catch(e){{drop();throw e}}}}}};\
if(typeof origXhrSend==='function'){{XMLHttpRequest.prototype.send=function(...a){{inFlight++;lastChange=Date.now();let dec=false;\
const drop=()=>{{if(!dec){{dec=true;inFlight=Math.max(0,inFlight-1);lastChange=Date.now()}}}};\
try{{this.addEventListener('loadend',drop,{{once:true}});return origXhrSend.apply(this,a)}}catch(e){{drop();throw e}}}}}};\
const restoreNet=()=>{{for(const r of readers){{try{{r.cancel().catch(()=>{{}})}}catch{{}}}}readers.clear();\
if(typeof origFetch==='function')window.fetch=origFetch;if(typeof origXhrSend==='function'&&window.XMLHttpRequest)XMLHttpRequest.prototype.send=origXhrSend}};\
const finish=(ready,loading,waitMatched,complete,netBusy)=>{{if(done)return;done=true;if(hardTimer)clearTimeout(hardTimer);if(obs)try{{obs.disconnect()}}catch{{}};restoreNet();\
resolve(JSON.stringify({{ready,loading,wait_matched:waitMatched,doc_ready:complete,network_busy:netBusy,text_len:textLen(),waited_ms:Date.now()-start}}))}};\
hardTimer=setTimeout(()=>{{const complete=docReady(),loading=ignoreLoading?false:hasLoading(),waitOk=matchesWait(),textOk=Boolean(waitFor)||minText===0||textLen()>=minText,netBusy=!waitFor&&inFlight>0;\
finish(complete&&!loading&&!netBusy&&waitOk&&textOk,loading,waitOk,complete,netBusy)}},maxMs);\
const startPoll=()=>{{if(done)return;if(document.body&&typeof MutationObserver!=='undefined'){{obs=new MutationObserver(muts=>{{for(const m of muts){{if(!inDev(m.target)){{lastChange=Date.now();break}}}}}});\
obs.observe(document.body,{{childList:true,subtree:true,characterData:true,attributes:true,attributeFilter:['class','aria-busy','data-loading','data-state','style']}})}};\
const tick=()=>{{if(done)return;const now=Date.now();\
if(performance&&performance.getEntriesByType){{const n=performance.getEntriesByType('resource').length;if(n!==resCount){{resCount=n;lastChange=now}}}}\
const complete=docReady(),loading=ignoreLoading?false:hasLoading();\
const waitOk=matchesWait();\
const textOk=Boolean(waitFor)||minText===0||textLen()>=minText;\
const netBusy=!waitFor&&inFlight>0;\
const quiet=inFlight===0&&(now-lastChange)>=quietMs;\
if(complete&&!loading&&!netBusy&&waitOk&&textOk&&quiet)return finish(true,false,true,true,false);\
if(now-start>=maxMs)return finish(complete&&!loading&&!netBusy&&waitOk&&textOk,loading,waitOk,complete,netBusy);\
setTimeout(tick,120)}};setTimeout(tick,120)}};\
const afterLoad=()=>{{if(done)return;const fonts=document.fonts?document.fonts.ready.catch(()=>{{}}):Promise.resolve();\
Promise.race([fonts,new Promise(r=>setTimeout(r,Math.min(2000,maxMs)))]).then(()=>{{lastChange=Date.now();startPoll()}})}};\
if(docReady())afterLoad();else{{window.addEventListener('load',afterLoad,{{once:true}})}}}})"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SettleOutcome {
    ready: bool,
    loading: bool,
    wait_matched: bool,
    doc_ready: bool,
    network_busy: bool,
    text_len: usize,
    waited_ms: u64,
}

impl Default for SettleOutcome {
    fn default() -> Self {
        Self { ready: true, loading: false, wait_matched: true, doc_ready: true, network_busy: false, text_len: 0, waited_ms: 0 }
    }
}

fn parse_settle(answer: &str) -> SettleOutcome {
    let Some(rest) = answer.strip_prefix("ok:") else { return SettleOutcome::default(); };
    let rest = rest.trim();
    // Quando um redirect/navegação SPA acontece durante o `eval`, `control.rs` anexa `" — a página foi para ..."` ou
    // devolve `undefined`: tratar `undefined` como não pronto (fail-closed) e extrair o literal JSON antes do sufixo.
    if rest.starts_with("undefined") {
        return SettleOutcome { ready: false, loading: false, wait_matched: false, doc_ready: false, network_busy: false, text_len: 0, waited_ms: 0 };
    }
    let decoded = serde_json::Deserializer::from_str(rest)
        .into_iter::<String>()
        .next()
        .and_then(Result::ok)
        .unwrap_or_else(|| rest.to_owned());
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&decoded) else { return SettleOutcome::default(); };
    if !v.is_object() { return SettleOutcome::default(); }
    SettleOutcome {
        ready: v["ready"].as_bool().unwrap_or(true),
        loading: v["loading"].as_bool().unwrap_or(false),
        wait_matched: v["wait_matched"].as_bool().unwrap_or(true),
        doc_ready: v["doc_ready"].as_bool().unwrap_or(true),
        network_busy: v["network_busy"].as_bool().unwrap_or(false),
        text_len: v["text_len"].as_u64().unwrap_or(0) as usize,
        waited_ms: v["waited_ms"].as_u64().unwrap_or(0),
    }
}

enum FinishOutcome {
    Done(Pair),
    Discarded,
    NotReady(SettleOutcome, Option<String>),
}

fn not_ready_message(stage: &str, settled: SettleOutcome, wait_for: Option<&str>, preserved: bool) -> String {
    let waited = (settled.waited_ms as f64 / 1000.0).max(0.1);
    let reason = if settled.loading {
        "a página ainda exibia indicador de carregamento/skeleton"
    } else if !settled.doc_ready {
        "o documento ainda não concluiu o carregamento"
    } else if settled.network_busy {
        "ainda havia requisições de rede pendentes"
    } else if wait_for.is_some() && !settled.wait_matched {
        "o elemento/texto esperado por wait_for não apareceu"
    } else {
        "o conteúdo da página ainda não terminou de carregar"
    };
    let hint = match wait_for {
        Some(target) => format!("confira se \"{target}\" aparece na tela e tente novamente"),
        None => "espere os dados carregarem ou passe wait_for (texto visível ou css=seletor) e tente novamente".into(),
    };
    if stage == "after" && preserved {
        format!("{reason} após {waited:.1}s; o print de before foi preservado — {hint}")
    } else if stage == "after" {
        format!("{reason} após {waited:.1}s — {hint}")
    } else {
        format!("{reason} após {waited:.1}s no before — {hint}")
    }
}

#[derive(Clone, Debug)]
struct Pending {
    id: String,
    url: String,
    x: f64,
    y: f64,
    masks: ViewportMasks,
    before_text_len: usize,
    before_loading: bool,
    wait_for: Option<String>,
    source: &'static str,
    created_at: u64,
    /// A vida do nome no Store quando o antes começou; o par só é publicado nela.
    life: u64,
    /// A vez do turno em que o antes nasceu; usado para validar re-enfileiramento após `NotReady`.
    turn: u64,
    /// Antes copiado de um par já fechado, para o depois poder ser tirado de novo: o par com esse id sai quando o novo
    /// fecha, e o fim de turno automático não o consome.
    repeat_of: Option<String>,
    /// Por que a cópia em HTML do antes não saiu; o par fica só com os prints.
    html_error: Option<String>,
}

impl Pending {
    fn owner(&self) -> bool { self.source == "owner" }
    /// Quem enxerga este antes: o dono só o dele; o automático, só os do turno; a tool, os do turno e as repetições.
    fn visible_to(&self, origin: Origin) -> bool {
        match origin { Origin::Owner => self.owner(), Origin::Auto => self.turn_bound(), Origin::Tool => !self.owner() }
    }
    /// O que o fim de turno automático e o antes automático enxergam.
    fn turn_bound(&self) -> bool { !self.owner() && self.repeat_of.is_none() }
}

/// O pendente e a vez de cada sessão sob a mesma trava: o registro do antes confere a vez que a captura viu.
#[derive(Default)]
struct Turns {
    pending: HashMap<String, Vec<Pending>>,
    /// Turno novo, fechar e trocar de nome apagam a vez; o antes em voo que viu a anterior não fica pendente.
    turn: HashMap<String, u64>,
}

/// De onde veio a captura: o automático só vale com o interruptor da conversa ligado e página local, e descarta
/// pares de 0% (sem regiões mudadas) sem gravar nem avisar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Auto,
    Tool,
    /// Os botões do dono no navegador: o antes dele não é apagado pelo turno novo nem fechado pelo fim do turno.
    Owner,
}

impl Origin {
    /// Como a origem vai gravada no par (`source`).
    fn as_str(self) -> &'static str { match self { Origin::Auto => "auto", Origin::Tool => "tool", Origin::Owner => "owner" } }
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

/// Passado isso no antes automático, a cópia em HTML fica de fora: o servidor desiste do antes em 10 s.
const AUTO_SNAPSHOT_UNTIL: std::time::Duration = std::time::Duration::from_secs(5);

/// O texto depois de `ok:`, sem as aspas quando ele vem como string JSON.
fn ok_value(text: &str) -> Option<String> {
    let value = text.strip_prefix("ok:")?.trim();
    Some(serde_json::from_str::<String>(value).unwrap_or_else(|_| value.to_owned()))
}

/// A fração mudada como o resumo a escreve: "14%", "0,4%", "0%".
pub fn percent(changed: f64) -> String {
    let p = changed.clamp(0.0, 1.0) * 100.0;
    let tenth = (p * 10.0).round() / 10.0;
    if p == 0.0 { "0%".into() } else if tenth < 1.0 { format!("{:.1}%", tenth.max(0.1)).replace('.', ",") } else { format!("{}%", p.round() as u64) }
}

/// Esquema, host, porta e o resto de um endereço http(s); outro esquema não é página.
fn parts(url: &str) -> Option<(&'static str, String, Option<u16>, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = match scheme.to_ascii_lowercase().as_str() { "http" => "http", "https" => "https", _ => return None };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let (host, port) = match authority.rfind(':').filter(|&i| !authority[i..].contains(']')) {
        Some(i) => (&authority[..i], Some(authority[i + 1..].parse::<u16>().ok()?)),
        None => (authority, None),
    };
    if host.is_empty() { return None }
    let tail = if tail.starts_with('/') { tail.to_owned() } else { format!("/{tail}") };
    Some((scheme, host.to_ascii_lowercase(), port, tail))
}

/// A mesma página escrita de outro jeito (barra final, porta padrão, caixa do host) compara igual.
pub fn normal(url: &str) -> String {
    let Some((scheme, host, port, tail)) = parts(url) else { return url.to_owned() };
    let default = if scheme == "http" { 80 } else { 443 };
    match port.filter(|&p| p != default) { Some(p) => format!("{scheme}://{host}:{p}{tail}"), None => format!("{scheme}://{host}{tail}") }
}

/// Onde fica o host de uma página.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    /// A própria máquina: loopback, `localhost`, `0.0.0.0`.
    Loopback,
    /// Rede local ou a tailnet: IP privado, de enlace, do Tailscale, nome sem domínio ou `.local`/`.ts.net`.
    Lan,
    Other,
}

/// O host de uma página http(s) e a porta dela.
fn page_host(url: &str) -> Option<(Host, u16)> {
    use std::net::IpAddr;
    let (scheme, host, port, _) = parts(url)?;
    let port = port.unwrap_or(if scheme == "http" { 80 } else { 443 });
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let ip = host.parse::<IpAddr>().map(|ip| match ip { IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4), v4 => v4 });
    let kind = match ip {
        Ok(ip) if ip.is_loopback() || ip.is_unspecified() => Host::Loopback,
        // 100.64.0.0/10 é a faixa do Tailscale.
        Ok(IpAddr::V4(v4)) if v4.is_private() || v4.is_link_local() || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64) => Host::Lan,
        Ok(IpAddr::V6(v6)) if v6.is_unique_local() || v6.is_unicast_link_local() => Host::Lan,
        Ok(_) => Host::Other,
        Err(_) if host == "localhost" || host.ends_with(".localhost") => Host::Loopback,
        Err(_) if !host.contains('.') || [".local", ".lan", ".home.arpa", ".internal", ".ts.net"].iter().any(|s| host.ends_with(s)) => Host::Lan,
        Err(_) => Host::Other,
    };
    Some((kind, port))
}

/// Endereço de página local: loopback, ou host da rede local numa porta em que um processo da sessão escuta. Só a
/// porta não basta: um site de fora na mesma porta não é a página da sessão. Página do próprio Hangar (comparação,
/// página da conversa) nunca é a tela em edição.
pub fn local_page(url: &str, session_ports: &[u16]) -> bool {
    !hangar_page(url) && page_host(url).is_some_and(|(host, port)| host == Host::Loopback || (host == Host::Lan && session_ports.contains(&port)))
}

fn hangar_page(url: &str) -> bool {
    let Some((_, _, _, tail)) = parts(url) else { return false };
    let path = tail.split(['?', '#']).next().unwrap_or_default();
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(segs.as_slice(), ["api", "sessions", _, "visual", _, "compare"] | ["api", "sessions", _, "pages", _])
}

pub struct Visual {
    pub store: Arc<Store>,
    turns: Mutex<Turns>,
    seq: AtomicU64,
}

impl Visual {
    pub fn new(root: std::path::PathBuf) -> Self { Self { store: Arc::new(Store::new(root)), turns: Mutex::default(), seq: AtomicU64::new(0) } }

    fn turns(&self) -> std::sync::MutexGuard<'_, Turns> { self.turns.lock().unwrap_or_else(PoisonError::into_inner) }

    /// Há antes do turno ou repetição da tool: o antes automático não abre outro (o after juntaria os dois). O do dono não conta.
    pub fn has_pending(&self, name: &str) -> bool { self.turns().pending.get(name).is_some_and(|p| p.iter().any(|p| !p.owner())) }

    /// A vez atual da sessão; a primeira leitura depois de apagada abre outra.
    fn turn(&self, name: &str) -> u64 {
        *self.turns().turn.entry(name.to_owned()).or_insert_with(|| self.seq.fetch_add(1, Ordering::Relaxed))
    }

    /// A sessão fechou: o antes pendente e os pares dela saem.
    pub fn forget(&self, name: &str) -> std::io::Result<()> {
        self.reset(name);
        self.store.forget(name)
    }

    /// A sessão trocou de nome: o antes pendente e os pares vão junto.
    pub fn rename(&self, old: &str, new: &str) -> std::io::Result<bool> {
        // O pendente que sobrou no nome novo é de outra vida: sai com a pasta dela.
        self.reset(new);
        let moved = self.store.rename(old, new)?;
        let life = self.store.life(new);
        let mut turns = self.turns();
        // O antes em voo no nome velho não fica pendente em nenhum dos dois.
        let prev_turn = turns.turn.remove(old);
        if let Some(mut left) = turns.pending.remove(old) {
            let new_turn = prev_turn.unwrap_or_else(|| self.seq.fetch_add(1, Ordering::Relaxed));
            turns.turn.insert(new.to_owned(), new_turn);
            for p in &mut left { p.life = life; p.turn = new_turn; }
            turns.pending.insert(new.to_owned(), left);
        }
        Ok(moved)
    }

    /// Fechar ou reaproveitar o nome: todo antes pendente sai, inclusive o do dono.
    pub fn reset(&self, name: &str) { self.drop_pending(name, |_| false); }

    /// Turno novo: o antes que sobrou de um turno interrompido sai, e o que ainda está em voo não fica pendente. O antes
    /// do dono fica: ele marca, pede a mudança ao agente e compara depois.
    pub fn reset_turn(&self, name: &str) { self.drop_pending(name, Pending::owner); }

    /// Encerra a vez do nome e descarta os antes pendentes, menos os que `keep` guarda.
    fn drop_pending(&self, name: &str, keep: impl Fn(&Pending) -> bool) {
        let left = {
            let mut turns = self.turns();
            turns.turn.remove(name);
            let (kept, left): (Vec<_>, Vec<_>) = turns.pending.remove(name).unwrap_or_default().into_iter().partition(|p| keep(p));
            if !kept.is_empty() { turns.pending.insert(name.to_owned(), kept); }
            left
        };
        for p in left { let _ = self.store.discard(name, &p.id); }
    }

    async fn frozen(&self, b: &dyn Browser, name: &str) -> Result<(f64, f64, ViewportMasks, usize, bool), String> {
        let answer = b.verb(name, "eval", &[FREEZE.into()]).await?;
        let v: serde_json::Value = serde_json::from_str(&ok_value(&answer).unwrap_or_default()).unwrap_or_default();
        let rects = v["masks"].as_array().map(|arr| {
            arr.iter().filter_map(|item| {
                let a = item.as_array()?;
                (a.len() == 4).then(|| Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?, a[3].as_f64()?])).flatten()
            }).collect()
        }).unwrap_or_default();
        let masks = ViewportMasks { width: v["vw"].as_f64().unwrap_or(0.0), height: v["vh"].as_f64().unwrap_or(0.0), rects };
        let text_len = v["text_len"].as_u64().unwrap_or(0) as usize;
        let loading = v["loading"].as_bool().unwrap_or(false);
        Ok((v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0), masks, text_len, loading))
    }

    async fn settle(&self, b: &dyn Browser, name: &str, wait_for: Option<&str>, min_text_len: usize, ignore_loading: bool) -> Result<SettleOutcome, String> {
        let max_ms = if wait_for.is_some() { WAIT_FOR_SETTLE_MS } else { DEFAULT_SETTLE_MS };
        let idle_budget = max_ms.saturating_sub(2_000).max(3_000);
        // Espera requisições HTTP/XHR ainda em voo via CDP `Network` (`control.rs::wait --idle`), pois
        // `performance.getEntriesByType('resource')` só enxerga respostas já concluídas.
        let idle_started = std::time::Instant::now();
        let network_busy = match b.verb(name, "wait", &["--idle".into(), "--timeout".into(), idle_budget.to_string()]).await {
            Ok(ans) => ans.trim_start().starts_with("erro:"),
            Err(err) if err.contains("wait --idle") => true,
            Err(err) => return Err(err),
        };
        let idle_elapsed = idle_started.elapsed().as_millis().min(idle_budget as u128) as u32;
        let remaining_ms = max_ms.saturating_sub(idle_elapsed).max(1_500);
        let js = build_settle_js(wait_for, min_text_len, ignore_loading, remaining_ms);
        let answer = b.verb(name, "eval", &[js]).await?;
        let mut outcome = parse_settle(&answer);
        outcome.waited_ms = outcome.waited_ms.saturating_add(idle_elapsed as u64);
        if network_busy && wait_for.is_none() {
            // Se o DOM estabilizou nos segundos restantes após o primeiro `wait --idle`, reconfirma rapidamente
            // se a requisição pendente já concluiu antes de devolver `NotReady`.
            let still_busy = if outcome.ready {
                let recheck_ms = max_ms.saturating_sub(outcome.waited_ms.min(max_ms as u64) as u32).max(800);
                let recheck_started = std::time::Instant::now();
                let busy = match b.verb(name, "wait", &["--idle".into(), "--timeout".into(), recheck_ms.to_string()]).await {
                    Ok(ans) => ans.trim_start().starts_with("erro:"),
                    Err(err) if err.contains("wait --idle") => true,
                    Err(err) => return Err(err),
                };
                outcome.waited_ms = outcome.waited_ms.saturating_add(recheck_started.elapsed().as_millis() as u64);
                busy
            } else {
                true
            };
            if still_busy {
                outcome.ready = false;
                outcome.network_busy = true;
            }
        }
        Ok(outcome)
    }

    /// Grava `<side>.html` e, no antes, `before.tree.json`. `Err`: o motivo de o par ficar só com os prints.
    async fn snapshot(&self, b: &dyn Browser, name: &str, id: &str, side: &str, deadline_ms: u32) -> Result<(Viewport, serde_json::Value), String> {
        let answer = b.verb(name, "eval", &[SNAPSHOT.replace("__DEADLINE_MS__", &deadline_ms.to_string())]).await?;
        let mut v: serde_json::Value = ok_value(&answer).and_then(|t| serde_json::from_str(&t).ok()).ok_or("a cópia em HTML voltou vazia")?;
        if let Some(error) = v["error"].as_str() { return Err(format!("cópia em HTML recusada: {error}")) }
        let serde_json::Value::String(html) = v["html"].take() else { return Err("a cópia em HTML veio sem html".into()) };
        let viewport = Viewport { vw: v["vw"].as_u64().unwrap_or(0) as u32 };
        let tree = v["tree"].take();
        // Até alguns MB em disco: fora das threads do runtime.
        let (store, name, id, side, tree_text) = (self.store.clone(), name.to_owned(), id.to_owned(), side.to_owned(), (side == "before").then(|| tree.to_string()));
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            store.save_doc(&name, &id, &format!("{side}.html"), html.as_bytes())?;
            if let Some(text) = tree_text { store.save_doc(&name, &id, "before.tree.json", text.as_bytes())?; }
            Ok(())
        }).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        Ok((viewport, tree))
    }

    /// Compara a árvore do antes (gravada) com a do depois e grava `html-diff.json`; bloqueante (leitura, LCS, escrita).
    fn html_diff(store: &Store, name: &str, id: &str, after: serde_json::Value) -> Result<(), String> {
        let before = std::fs::read(store.doc(name, id, "before.tree.json").map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let before: crate::html_diff::Tree = serde_json::from_slice(&before).map_err(|e| format!("árvore do antes ilegível: {e}"))?;
        let after: crate::html_diff::Tree = serde_json::from_value(after).map_err(|e| format!("árvore do depois ilegível: {e}"))?;
        let diff = crate::html_diff::diff(&before, &after);
        store.save_doc(name, id, "html-diff.json", &serde_json::to_vec(&diff).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }

    async fn shot(&self, b: &dyn Browser, name: &str, path: &std::path::Path) -> Result<(), String> {
        if let Some(dir) = path.parent() { tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?; }
        b.verb(name, "shot", &[path.display().to_string()]).await.map(|_| ())
    }

    /// Print de antes da página aberta (ou de `url`, que a tool abre antes). `Ok(None)`: nada a capturar agora.
    /// `abandon`: quem pediu já desistiu (prazo do hook); o print sai, a página descongela, mas o par não fica pendente.
    pub async fn before(&self, b: &dyn Browser, name: &str, origin: Origin, url: Option<&str>, abandon: Option<Arc<AtomicBool>>)
        -> Result<Option<String>, String> {
        self.before_with_wait(b, name, origin, url, None, abandon).await
    }

    /// Variante de `before` que aceita `wait_for` (texto visível ou `css=<seletor>`) para aguardar dados reais da tela
    /// antes do print, reutilizando o mesmo critério no `after`.
    pub async fn before_with_wait(&self, b: &dyn Browser, name: &str, origin: Origin, url: Option<&str>, wait_for: Option<&str>, abandon: Option<Arc<AtomicBool>>)
        -> Result<Option<String>, String> {
        if origin == Origin::Auto && (!self.store.enabled(name) || self.has_pending(name)) { return Ok(None) }
        let started = std::time::Instant::now();
        let wait_for = wait_for.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let (turn, life) = (self.turn(name), self.store.life(name));
        if let Some(url) = url {
            // Habilita o domínio `Network` antes da navegação para capturar requisições disparadas no primeiro carregamento.
            let _ = b.verb(name, "network", &[]).await;
            b.verb(name, "goto", &[url.to_owned()]).await?;
        }
        let current = match b.verb(name, "url", &[]).await {
            Ok(answer) => normal(&ok_value(&answer).unwrap_or_default()),
            Err(_) if origin == Origin::Auto => return Ok(None),
            Err(e) => return Err(e),
        };
        if origin != Origin::Auto && hangar_page(&current) {
            return Err("a aba ativa do navegador da sessão é uma página do Hangar (a comparação): volte à aba da página ou passe url".into());
        }
        if origin == Origin::Auto {
            // A lista das portas só é lida quando o host não é a própria máquina.
            let local = !hangar_page(&current) && match page_host(&current) {
                Some((Host::Loopback, _)) => true,
                Some((Host::Lan, _)) => local_page(&current, &b.session_ports(name).await),
                Some((Host::Other, _)) | None => false,
            };
            if !local { return Ok(None) }
        }
        let stale_pending = {
            let mut turns = self.turns();
            // O antes novo do dono troca o anterior só depois de gravado (no registro, abaixo): falhar aqui não o perde.
            if origin != Origin::Owner
                && let Some(list) = turns.pending.get_mut(name)
                && let Some(pos) = list.iter().position(|p| p.url == current && p.visible_to(origin))
            {
                let p = &mut list[pos];
                // Se a tool chamou `before` sobre um automático em skeleton ou mudou o `wait_for` (inclusive sobre um
                // `before` explícito anterior), descarta o pendente e recaptura já validando o novo critério. Antes novo
                // da tool sobre uma repetição sempre recaptura.
                let must_recapture = (origin == Origin::Tool && p.repeat_of.is_some())
                    || (origin == Origin::Tool
                        && ((p.source == "auto" && (p.before_loading || wait_for.is_some()))
                            || (wait_for.is_some() && p.wait_for != wait_for)));
                if must_recapture {
                    Some(list.remove(pos))
                } else {
                    if origin == Origin::Tool {
                        p.source = "tool";
                    }
                    return Ok(Some(current))
                }
            } else {
                None
            }
        };
        if let Some(old_pending) = stale_pending {
            let _ = self.store.discard(name, &old_pending.id);
        }
        // Quando a tool acabou de navegar ou pediu `wait_for` (ou sempre na chamada explícita), espera a página
        // assentar e os skeletons desaparecerem antes de capturar o `before`.
        if origin != Origin::Auto || url.is_some() || wait_for.is_some() {
            let settled = self.settle(b, name, wait_for.as_deref(), 0, false).await?;
            if !settled.ready && origin != Origin::Auto {
                return Err(not_ready_message("before", settled, wait_for.as_deref(), false));
            }
        }
        let id = format!("{}-{}", now_ms(), self.seq.fetch_add(1, Ordering::Relaxed));
        let path = self.store.file(name, &id, "before").map_err(|e| e.to_string())?;
        let (x, y, masks, before_text_len, before_loading) = self.frozen(b, name).await?;
        if origin == Origin::Auto && before_loading {
            let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
            self.store.drop_empty(name);
            return Ok(None);
        }
        let shot = self.shot(b, name, &path).await;
        let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
        if let Err(e) = shot { let _ = self.store.discard(name, &id); return Err(e) }
        // O antes automático segura a edição e tem prazo (o plugin desiste): com ele quase vencido, o par sai só com os prints.
        let late = origin == Origin::Auto && (abandon.as_ref().is_some_and(|a| a.load(Ordering::Acquire)) || started.elapsed() > AUTO_SNAPSHOT_UNTIL);
        let html_error = if late { Some("sem tempo para a cópia em HTML no antes automático".to_owned()) } else {
            self.snapshot(b, name, &id, "before", if origin == Origin::Auto { 1_500 } else { 3_000 }).await.err()
        };
        // Sem a cópia do antes, a do depois não serve: some junto.
        if html_error.is_some() { self.store.drop_doc(name, &id, "before.html"); }
        let source = origin.as_str();
        // Desistência, vez e registro sob a mesma trava: quem desistiu depois daqui já tinha o print de antes da edição.
        // O antes do dono não depende do turno, só da vida do nome (fechar e trocar de nome a encerram).
        let mut turns = self.turns();
        let stale = if origin == Origin::Owner { self.store.life(name) != life } else { turns.turn.get(name) != Some(&turn) };
        if stale || abandon.is_some_and(|a| a.load(Ordering::Acquire)) {
            drop(turns);
            self.store.discard(name, &id).map_err(|e| format!("print de antes abandonado ficou no disco: {e}"))?;
            if stale {
                self.store.drop_empty(name);
                if origin != Origin::Auto { return Err("a sessão começou outro turno, fechou ou trocou de nome durante o print de antes".into()) }
            }
            return Ok(None)
        }
        let list = turns.pending.entry(name.to_owned()).or_default();
        // Antes novo do dono troca o dele na mesma página; antes novo da tool encerra as repetições de comparações anteriores.
        let superseded = |p: &Pending| match origin {
            Origin::Owner => p.owner() && p.url == current,
            Origin::Tool => p.repeat_of.is_some(),
            Origin::Auto => false,
        };
        let (replaced, keep): (Vec<_>, Vec<_>) = std::mem::take(list).into_iter().partition(|p| superseded(p));
        *list = keep;
        list.push(Pending {
            id, url: current.clone(), x, y, masks, before_text_len, before_loading, wait_for, source, created_at: now_ms(), life, turn,
            repeat_of: None, html_error,
        });
        drop(turns);
        for p in replaced { let _ = self.store.discard(name, &p.id); }
        Ok(Some(current))
    }

    /// Print de depois de cada antes da sessão (só o de `url`, quando dado): mesma página, mesma rolagem.
    /// Na captura automática (`Origin::Auto`), pares sem mudança (0%, sem regiões) ou ainda em skeleton são descartados
    /// sem gravar nem avisar.
    pub async fn after(&self, b: &dyn Browser, name: &str, origin: Origin, url: Option<&str>) -> Vec<Result<Pair, String>> {
        self.after_with_wait(b, name, origin, url, None).await
    }

    /// Variante de `after` que aceita `wait_for` (sobrescreve ou complementa o critério salvo no `before`).
    pub async fn after_with_wait(&self, b: &dyn Browser, name: &str, origin: Origin, url: Option<&str>, wait_for: Option<&str>) -> Vec<Result<Pair, String>> {
        let wait_override = wait_for.map(str::trim).filter(|s| !s.is_empty());
        let taken: Vec<Pending> = {
            let mut turns = self.turns();
            let list = turns.pending.entry(name.to_owned()).or_default();
            let (now, keep): (Vec<_>, Vec<_>) = list.drain(..).partition(|p| p.visible_to(origin) && url.is_none_or(|u| p.url == normal(u)));
            *list = keep;
            now
        };
        let mut out = Vec::new();
        for p in taken {
            // Antes apagado do disco (a limpeza de pastas sem par, depois de um dia): é como não haver antes.
            if !self.store.file(name, &p.id, "before").is_ok_and(|f| f.exists()) {
                if origin != Origin::Auto { out.push(Err("o print de antes foi apagado pela limpeza de pastas antigas: marque ou tire o antes de novo".into())); }
                continue
            }
            let keep_unchanged = origin != Origin::Auto || p.source != "auto";
            match self.finish(b, name, &p, origin, keep_unchanged, wait_override).await {
                Ok(FinishOutcome::Done(pair)) => {
                    // O par anterior da mesma repetição sai: o novo depois o substitui.
                    if let Some(old) = &p.repeat_of { let _ = self.store.discard(name, old); }
                    // Só a tool repete o depois; o "Comparar" do dono fecha o par.
                    if origin == Origin::Tool { self.keep_for_repeat(name, &p, &pair.id); }
                    out.push(Ok(pair))
                }
                Ok(FinishOutcome::Discarded) => {}
                Ok(FinishOutcome::NotReady(settled, used_wait)) => {
                    // Na chamada explícita da tool, preserva o `before` pendente apenas se a vida e o turno continuam os mesmos;
                    // caso contrário descarta o arquivo para não vazar `before.png` nem reinserir em outro turno.
                    let preserved = if origin != Origin::Auto {
                        let mut turns = self.turns();
                        if self.still_valid(&turns, name, &p) {
                            turns.pending.entry(name.to_owned()).or_default().push(p);
                            true
                        } else {
                            drop(turns);
                            let _ = self.store.discard(name, &p.id);
                            self.store.drop_empty(name);
                            false
                        }
                    } else {
                        let _ = self.store.discard(name, &p.id);
                        self.store.drop_empty(name);
                        false
                    };
                    if origin != Origin::Auto {
                        out.push(Err(not_ready_message("after", settled, used_wait.as_deref(), preserved)));
                    }
                }
                Err(error) => {
                    // A repetição da tool continua valendo depois de um erro (servidor de dev fora do ar, por exemplo).
                    let kept = p.repeat_of.is_some() && {
                        let mut turns = self.turns();
                        let valid = self.still_valid(&turns, name, &p);
                        if valid { turns.pending.entry(name.to_owned()).or_default().push(p.clone()); }
                        valid
                    };
                    if !kept {
                        let _ = self.store.discard(name, &p.id);
                        self.store.drop_empty(name);
                    }
                    out.push(Err(error));
                }
            }
        }
        if out.iter().any(Result::is_ok) { b.announce(name); }
        out
    }

    /// O pendente ainda vale: mesma vida do nome e, fora o do dono, o mesmo turno.
    fn still_valid(&self, turns: &Turns, name: &str, p: &Pending) -> bool {
        p.life == self.store.life(name) && (p.owner() || turns.turn.get(name) == Some(&p.turn))
    }

    /// Depois de um par pedido (tool ou dono), copia o antes para um pendente novo: chamar o depois de novo compara contra o
    /// mesmo antes, num par de id novo (os prints de um id nunca mudam), sem voltar ao "não há print de antes".
    fn keep_for_repeat(&self, name: &str, p: &Pending, pair_id: &str) {
        let id = format!("{}-{}", now_ms(), self.seq.fetch_add(1, Ordering::Relaxed));
        if self.store.copy_before(name, pair_id, &id).is_err() { let _ = self.store.discard(name, &id); return }
        let mut turns = self.turns();
        if !self.still_valid(&turns, name, p) { drop(turns); let _ = self.store.discard(name, &id); return }
        turns.pending.entry(name.to_owned()).or_default().push(Pending { id, repeat_of: Some(pair_id.to_owned()), ..p.clone() });
    }

    async fn finish(&self, b: &dyn Browser, name: &str, p: &Pending, origin: Origin, keep_unchanged: bool, wait_override: Option<&str>) -> Result<FinishOutcome, String> {
        let current = b.verb(name, "url", &[]).await.ok().and_then(|a| ok_value(&a)).map(|u| normal(&u)).unwrap_or_default();
        // Garante `Network` habilitado antes do reload/goto para o `wait --idle` ver fetches iniciados no mount.
        let _ = b.verb(name, "network", &[]).await;
        if current == p.url { b.verb(name, "reload", &[]).await?; } else { b.verb(name, "goto", std::slice::from_ref(&p.url)).await?; }
        let effective_wait = wait_override.or(p.wait_for.as_deref());
        // Quando o `before` já tinha conteúdo substancial (ex.: tabela/lista preenchida) e nenhum `wait_for` explícito
        // foi informado, exige pelo menos um terço do texto visível no `after` para evitar comparar tela pronta contra
        // tela ainda vazia/carregando.
        let min_text_len = if effective_wait.is_none() && p.before_text_len >= 200 { p.before_text_len / 3 } else { 0 };
        // Só chamada explícita da tool (`origin == Origin::Tool`) pode tolerar loader permanente visto no `before`;
        // finalização automática (`Origin::Auto`) nunca ignora skeletons, mesmo fechando um `before` da tool.
        let ignore_loading = origin != Origin::Auto && p.before_loading;
        let settled = self.settle(b, name, effective_wait, min_text_len, ignore_loading).await?;
        if !settled.ready {
            return Ok(FinishOutcome::NotReady(settled, effective_wait.map(str::to_owned)));
        }
        let path = self.store.file(name, &p.id, "after").map_err(|e| e.to_string())?;
        // Congela antes de rolar: a rolagem suave da página levaria o print para o meio do caminho.
        let (_, _, after_masks, _, _) = self.frozen(b, name).await?;
        // Descongela também quando a rolagem falha: a página continua sendo a da pessoa.
        let scroll = format!("scrollTo({{left:{},top:{},behavior:'instant'}})", p.x, p.y);
        let shot = match b.verb(name, "eval", &[scroll]).await { Ok(_) => self.shot(b, name, &path).await, Err(e) => Err(e) };
        let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
        shot?;
        let (viewport, html_error) = match &p.html_error {
            Some(error) => (Viewport::default(), Some(error.clone())),
            None => match self.snapshot(b, name, &p.id, "after", 3_000).await {
                Ok((viewport, tree)) => {
                    let (store, at, id) = (self.store.clone(), name.to_owned(), p.id.clone());
                    match tokio::task::spawn_blocking(move || Self::html_diff(&store, &at, &id, tree)).await {
                        Ok(Ok(())) => (viewport, None),
                        Ok(Err(error)) => (viewport, Some(error)),
                        Err(error) => (viewport, Some(error.to_string())),
                    }
                }
                Err(error) => (Viewport::default(), Some(error)),
            },
        };
        let (store, name, p) = (self.store.clone(), name.to_owned(), p.clone());
        let pair = tokio::task::spawn_blocking(move || {
            // O par do dono e a repetição entram no turno em que foram fechados, não no do antes.
            let created_at = if p.owner() || p.repeat_of.is_some() { now_ms() } else { p.created_at };
            let meta = CompleteMeta { id: &p.id, url: &p.url, source: p.source, created_at, life: p.life,
                before_masks: &p.masks, after_masks: &after_masks, vw: viewport.vw, html_error: html_error.as_deref() };
            store.complete_captured(&name, meta, keep_unchanged)
        })
        .await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        Ok(match pair {
            Some(pair) => FinishOutcome::Done(pair),
            None => FinishOutcome::Discarded,
        })
    }

    /// O texto que volta ao agente: quanto mudou e onde está a imagem da diferença.
    pub fn report(&self, name: &str, pairs: &[Result<Pair, String>]) -> Option<String> {
        let mut lines = Vec::new();
        for pair in pairs {
            match pair {
                Ok(pair) => {
                    let diff = self.store.file(name, &pair.id, "diff").map(|p| p.display().to_string()).unwrap_or_default();
                    let html = match (&pair.html_changes, &pair.html_error) {
                        (Some(c), _) => format!(" No HTML: {} novo(s) ou alterado(s), {} só de estilo, {} saíram.", c.added + c.changed, c.styled, c.removed),
                        (None, Some(error)) => format!(" Sem a comparação em HTML: {error}."),
                        (None, None) => String::new(),
                    };
                    lines.push(format!("- {}: {} da tela mudou em {} região(ões). Diferença: {diff}{html}", pair.url, percent(pair.changed), pair.regions.len()));
                }
                Err(e) => lines.push(format!("- o print de depois falhou: {e}")),
            }
        }
        if lines.is_empty() { return None }
        Some(format!("[hangar] Prints de antes e depois da página aberta no navegador desta sessão:\n{}\nNa imagem da diferença, rosa são os pixels \
que mudaram e as caixas vermelhas, as regiões. Confira com Read se a tela mudou só onde devia; se sim, mostre ao dono uma vez, por html_render com before_after (before.png e after.png estão na \
pasta da diferença), e encerre sem repetir este aviso.",
            lines.join("\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_pages_are_captured_automatically() {
        assert!(local_page("http://localhost:5173/pedidos", &[]));
        assert!(local_page("http://127.0.0.1:3000/", &[]));
        assert!(local_page("http://app.localhost/", &[]));
        assert!(local_page("http://[::1]:8080/", &[]));
        assert!(local_page("http://[::ffff:127.0.0.1]:3000/", &[]));
        assert!(local_page("http://192.168.0.10:5173/", &[5173]));
        assert!(!local_page("http://192.168.0.10:5173/", &[3000]));
        assert!(local_page("http://100.64.0.2:5173/", &[5173]), "tailnet");
        assert!(local_page("http://notebook:5173/", &[5173]));
        assert!(local_page("http://notebook.local:5173/", &[5173]));
        assert!(local_page("http://[fd7a:115c:a1e0::1]:5173/", &[5173]));
        assert!(!local_page("https://example.com:5173/", &[5173]), "site de fora na porta da sessão");
        assert!(!local_page("http://8.8.8.8:5173/", &[5173]));
        assert!(!local_page("https://github.com/", &[]));
        assert!(!local_page("file:///tmp/x.html", &[]));
        assert!(!local_page("about:blank", &[]));
        assert!(!local_page("http://127.0.0.1:8765/api/sessions/s/visual/1-0/compare?page_ticket=x", &[]), "a comparação do Hangar");
        assert!(local_page("http://localhost:3000/api/sessions/123", &[]), "tela do projeto com o mesmo começo de caminho");
    }

    const PAGE: &str = "http://localhost:5173/";

    type Hook = Box<dyn Fn() + Send + Sync>;

    /// Navegador de mentira: grava o print, anota os verbos e roda o gancho logo depois do verbo marcado.
    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
        announced: Mutex<Vec<String>>,
        fail_scroll: bool,
        change_after: bool,
        badge_only: bool,
        before_loading: bool,
        wait_idle_timeout: bool,
        settle_reply: Option<String>,
        before_text_len: usize,
        hook: Mutex<Option<(&'static str, Hook)>>,
    }

    impl Browser for Fake {
        fn verb<'a>(&'a self, _name: &'a str, verb: &'a str, args: &'a [String]) -> Fut<'a, Result<String, String>> {
            Box::pin(async move {
                let arg = args.first().cloned().unwrap_or_default();
                self.calls.lock().unwrap().push(if verb == "eval" { arg.clone() } else { verb.to_owned() });
                let answer = match verb {
                    "url" => Ok(format!("ok: {}", serde_json::to_string(PAGE).unwrap())),
                    "wait" if self.wait_idle_timeout && arg == "--idle" => {
                        Err("erro: wait --idle --timeout 6000 nao aconteceu em 6000ms".into())
                    }
                    "shot" => {
                        let mut img = image::RgbaImage::from_pixel(100, 50, image::Rgba([1, 2, 3, 255]));
                        if self.change_after && arg.ends_with("after.png") {
                            img = image::RgbaImage::from_pixel(100, 50, image::Rgba([240, 240, 240, 255]));
                        } else if self.badge_only && arg.ends_with("after.png") {
                            for y in 36..48 { for x in 4..40 { img.put_pixel(x, y, image::Rgba([220, 40, 40, 255])); } }
                        }
                        let mut png = Vec::new();
                        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
                        std::fs::write(&arg, png).unwrap();
                        Ok("ok".into())
                    }
                    "eval" if self.badge_only && arg == FREEZE => {
                        let payload = serde_json::json!({"x": 0, "y": 0, "vw": 100, "vh": 50, "masks": [[0, 34, 44, 16]], "text_len": self.before_text_len, "loading": self.before_loading});
                        Ok(format!("ok: {}", serde_json::to_string(&payload.to_string()).unwrap()))
                    }
                    "eval" if arg == FREEZE && (self.before_text_len > 0 || self.before_loading) => {
                        let payload = serde_json::json!({"x": 0, "y": 0, "vw": 100, "vh": 50, "masks": [], "text_len": self.before_text_len, "loading": self.before_loading});
                        Ok(format!("ok: {}", serde_json::to_string(&payload.to_string()).unwrap()))
                    }
                    "eval" if arg.starts_with("new Promise(resolve=>") => {
                        if let Some(reply) = &self.settle_reply {
                            Ok(format!("ok: {}", serde_json::to_string(reply).unwrap()))
                        } else {
                            Ok("ok".into())
                        }
                    }
                    "eval" if self.fail_scroll && arg.starts_with("scrollTo") => Err("erro: scroll".into()),
                    _ => Ok("ok".into()),
                };
                if let Some((at, hook)) = self.hook.lock().unwrap().as_ref() && *at == verb { hook(); }
                answer
            })
        }

        fn session_ports<'a>(&'a self, _name: &'a str) -> Fut<'a, Vec<u16>> { Box::pin(async { Vec::new() }) }

        fn announce(&self, name: &str) { self.announced.lock().unwrap().push(name.to_owned()); }
    }

    fn setup() -> (tempfile::TempDir, Arc<Visual>, Fake) {
        let dir = tempfile::tempdir().unwrap();
        let visual = Arc::new(Visual::new(dir.path().to_owned()));
        (dir, visual, Fake::default())
    }

    fn after_verb(b: &Fake, verb: &'static str, hook: impl Fn() + Send + Sync + 'static) { *b.hook.lock().unwrap() = Some((verb, Box::new(hook))); }

    #[tokio::test]
    async fn the_tool_after_can_run_again_against_the_same_before() {
        let (_dir, visual, mut b) = setup();
        b.change_after = true;
        assert_eq!(visual.before(&b, "s", Origin::Tool, None, None).await, Ok(Some(PAGE.to_owned())));
        let first = visual.after(&b, "s", Origin::Tool, None).await;
        let [Ok(first)] = first.as_slice() else { panic!("{first:?}") };
        let second = visual.after(&b, "s", Origin::Tool, None).await;
        let [Ok(second)] = second.as_slice() else { panic!("segundo after sem par: {second:?}") };
        assert_ne!(second.id, first.id, "id novo: os prints de um id não mudam");
        let ids: Vec<String> = visual.store.list("s").into_iter().map(|p| p.id).collect();
        assert_eq!(ids, [second.id.clone()], "o par anterior da repetição sai");
    }

    #[tokio::test]
    async fn the_turn_end_does_not_close_a_repetition_of_the_tool() {
        let (_dir, visual, mut b) = setup();
        b.change_after = true;
        visual.before(&b, "s", Origin::Tool, None, None).await.unwrap();
        assert!(matches!(visual.after(&b, "s", Origin::Tool, None).await.as_slice(), [Ok(_)]));
        assert!(visual.after(&b, "s", Origin::Auto, None).await.is_empty(), "o fim do turno não fecha a repetição");
        assert_eq!(visual.store.list("s").len(), 1);
    }

    #[tokio::test]
    async fn the_owner_before_survives_the_agent_turn() {
        let (_dir, visual, mut b) = setup();
        b.change_after = true;
        assert_eq!(visual.before(&b, "s", Origin::Owner, None, None).await, Ok(Some(PAGE.to_owned())));
        assert!(!visual.has_pending("s"), "o antes do dono não segura o antes automático do turno");
        visual.reset_turn("s");
        assert!(visual.after(&b, "s", Origin::Auto, None).await.is_empty(), "o fim do turno não fecha o par do dono");
        assert!(visual.after(&b, "s", Origin::Tool, None).await.is_empty(), "a tool também não");
        let pairs = visual.after(&b, "s", Origin::Owner, None).await;
        let [Ok(pair)] = pairs.as_slice() else { panic!("{pairs:?}") };
        assert_eq!(pair.source, "owner");
    }

    #[tokio::test]
    async fn an_edit_after_a_tool_compare_does_not_add_a_second_before() {
        let (_dir, visual, mut b) = setup();
        b.change_after = true;
        visual.before(&b, "s", Origin::Tool, None, None).await.unwrap();
        assert!(matches!(visual.after(&b, "s", Origin::Tool, None).await.as_slice(), [Ok(_)]));
        assert_eq!(visual.before(&b, "s", Origin::Auto, None, None).await, Ok(None), "a repetição já serve de antes");
        assert!(matches!(visual.after(&b, "s", Origin::Tool, None).await.as_slice(), [Ok(_)]), "um par só");
    }

    #[tokio::test]
    async fn the_owner_compare_closes_the_pair() {
        let (_dir, visual, mut b) = setup();
        b.change_after = true;
        visual.before(&b, "s", Origin::Owner, None, None).await.unwrap();
        assert!(matches!(visual.after(&b, "s", Origin::Owner, None).await.as_slice(), [Ok(_)]));
        assert!(visual.after(&b, "s", Origin::Owner, None).await.is_empty(), "sem antes escondido depois do Comparar");
    }

    #[tokio::test]
    async fn closing_the_session_drops_the_owner_before() {
        let (_dir, visual, b) = setup();
        visual.before(&b, "s", Origin::Owner, None, None).await.unwrap();
        visual.forget("s").unwrap();
        assert!(visual.after(&b, "s", Origin::Owner, None).await.is_empty());
    }

    #[tokio::test]
    async fn a_pending_before_follows_a_rename_and_is_published_there() {
        let (dir, visual, mut b) = setup();
        b.change_after = true;
        assert_eq!(visual.before(&b, "s", Origin::Auto, None, None).await, Ok(Some(PAGE.to_owned())));
        assert!(visual.has_pending("s"));
        visual.rename("s", "t").unwrap();
        assert!(!visual.has_pending("s") && visual.has_pending("t"));
        let pairs = visual.after(&b, "t", Origin::Auto, None).await;
        assert!(matches!(pairs.as_slice(), [Ok(_)]), "{pairs:?}");
        assert_eq!(visual.store.list("t").len(), 1);
        assert_eq!(b.announced.lock().unwrap().as_slice(), ["t"]);
        assert!(!dir.path().join(crate::store::folder("s")).exists());
    }

    #[tokio::test]
    async fn an_unchanged_automatic_capture_is_discarded_without_announcing_or_reporting() {
        let (dir, visual, b) = setup();
        assert_eq!(visual.before(&b, "s", Origin::Auto, None, None).await, Ok(Some(PAGE.to_owned())));
        let pairs = visual.after(&b, "s", Origin::Auto, None).await;
        assert!(pairs.is_empty(), "{pairs:?}");
        assert!(visual.report("s", &pairs).is_none());
        assert!(visual.store.list("s").is_empty());
        assert!(b.announced.lock().unwrap().is_empty());
        assert!(!dir.path().join(crate::store::folder("s")).exists(), "par de 0% descartado não deixa pasta vazia");
    }

    #[tokio::test]
    async fn an_automatic_capture_changing_only_inside_auto_badge_mask_is_discarded() {
        let (dir, visual, mut b) = setup();
        b.badge_only = true;
        assert_eq!(visual.before(&b, "s", Origin::Auto, None, None).await, Ok(Some(PAGE.to_owned())));
        let pairs = visual.after(&b, "s", Origin::Auto, None).await;
        assert!(pairs.is_empty(), "{pairs:?}");
        assert!(visual.report("s", &pairs).is_none());
        assert!(visual.store.list("s").is_empty());
        assert!(b.announced.lock().unwrap().is_empty());
        assert!(!dir.path().join(crate::store::folder("s")).exists());
    }

    #[tokio::test]
    async fn an_unchanged_tool_capture_is_kept_and_reported() {
        let (_dir, visual, b) = setup();
        assert_eq!(visual.before(&b, "s", Origin::Tool, None, None).await, Ok(Some(PAGE.to_owned())));
        let pairs = visual.after(&b, "s", Origin::Tool, None).await;
        assert!(matches!(pairs.as_slice(), [Ok(p)] if p.changed == 0.0 && p.regions.is_empty()), "{pairs:?}");
        let report = visual.report("s", &pairs).expect("tool devolve o relatório de 0%");
        assert!(report.contains("0% da tela mudou"), "{report}");
        assert_eq!(visual.store.list("s").len(), 1);
        assert_eq!(b.announced.lock().unwrap().as_slice(), ["s"]);

        // Antes automático reutilizado por uma chamada explícita da tool também devolve 0% em vez de "não há print de antes".
        assert_eq!(visual.before(&b, "u", Origin::Auto, None, None).await, Ok(Some(PAGE.to_owned())));
        let pairs = visual.after(&b, "u", Origin::Tool, None).await;
        assert!(matches!(pairs.as_slice(), [Ok(p)] if p.changed == 0.0), "{pairs:?}");
        assert!(visual.report("u", &pairs).is_some());

        // Antes pedido pela tool que sobra até o Stop automático também é mantido.
        assert_eq!(visual.before(&b, "v", Origin::Tool, None, None).await, Ok(Some(PAGE.to_owned())));
        let pairs = visual.after(&b, "v", Origin::Auto, None).await;
        assert!(matches!(pairs.as_slice(), [Ok(p)] if p.changed == 0.0), "{pairs:?}");
        assert!(visual.report("v", &pairs).is_some());

        // Antes automático que a tool reaproveita com before também é mantido quando o Stop fecha o par.
        assert_eq!(visual.before(&b, "w", Origin::Auto, None, None).await, Ok(Some(PAGE.to_owned())));
        assert_eq!(visual.before(&b, "w", Origin::Tool, None, None).await, Ok(Some(PAGE.to_owned())));
        let pairs = visual.after(&b, "w", Origin::Auto, None).await;
        assert!(matches!(pairs.as_slice(), [Ok(p)] if p.changed == 0.0), "{pairs:?}");
        assert!(visual.report("w", &pairs).is_some());
    }

    #[tokio::test]
    async fn a_turn_that_starts_during_the_before_drops_it() {
        let (dir, visual, b) = setup();
        let v = visual.clone();
        after_verb(&b, "shot", move || v.reset("s"));
        assert_eq!(visual.before(&b, "s", Origin::Auto, None, None).await, Ok(None));
        assert!(!visual.has_pending("s"));
        assert!(!dir.path().join(crate::store::folder("s")).exists(), "o print descartado não deixa a pasta");
        assert!(visual.before(&b, "s", Origin::Tool, None, None).await.is_err(), "a tool diz por que não ficou");
        assert!(b.calls.lock().unwrap().iter().filter(|c| *c == UNFREEZE).count() == 2);
    }

    #[tokio::test]
    async fn a_session_closed_or_renamed_during_a_capture_keeps_nothing() {
        let (dir, visual, b) = setup();
        let v = visual.clone();
        after_verb(&b, "shot", move || { v.rename("s", "t").unwrap(); });
        assert_eq!(visual.before(&b, "s", Origin::Auto, None, None).await, Ok(None));
        assert!(!visual.has_pending("s") && !visual.has_pending("t"));

        *b.hook.lock().unwrap() = None;
        assert!(visual.before(&b, "u", Origin::Auto, None, None).await.unwrap().is_some());
        let v = visual.clone();
        // Fechada antes do print de depois: o print não recria a pasta.
        after_verb(&b, "reload", move || v.forget("u").unwrap());
        let pairs = visual.after(&b, "u", Origin::Auto, None).await;
        assert!(matches!(pairs.as_slice(), [Err(_)]), "{pairs:?}");
        assert!(!dir.path().join(crate::store::folder("u")).exists(), "o par da sessão fechada não volta ao disco");
    }

    #[tokio::test]
    async fn the_page_unfreezes_when_scrolling_back_fails() {
        let (_dir, visual, mut b) = setup();
        b.fail_scroll = true;
        visual.before(&b, "s", Origin::Auto, None, None).await.unwrap();
        b.calls.lock().unwrap().clear();
        let pairs = visual.after(&b, "s", Origin::Auto, None).await;
        assert!(matches!(pairs.as_slice(), [Err(_)]), "{pairs:?}");
        assert_eq!(b.calls.lock().unwrap().last().map(String::as_str), Some(UNFREEZE));
    }

    #[test]
    fn the_same_page_written_differently_matches() {
        assert_eq!(normal("http://localhost:5173"), normal("http://localhost:5173/"));
        assert_eq!(normal("http://localhost:80/a"), normal("http://localhost/a"));
        assert_eq!(normal("HTTP://LocalHost:5173/a?b=1"), "http://localhost:5173/a?b=1");
        assert_eq!(normal("about:blank"), "about:blank");
    }

    #[test]
    fn the_share_reads_like_the_clients() {
        assert_eq!(percent(0.142), "14%");
        assert_eq!(percent(0.004), "0,4%");
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.0099), "1%");
        assert_eq!(percent(0.000_1), "0,1%");
    }

    #[tokio::test]
    async fn loading_after_is_discarded_for_auto_and_preserves_pending_for_tool() {
        let (dir, visual, mut b) = setup();
        b.change_after = true;
        b.before_text_len = 600;
        assert_eq!(visual.before(&b, "auto-s", Origin::Auto, None, None).await, Ok(Some(PAGE.to_owned())));
        b.settle_reply = Some(r#"{"ready":false,"loading":true,"wait_matched":true,"text_len":40,"waited_ms":8000}"#.into());
        let auto_pairs = visual.after(&b, "auto-s", Origin::Auto, None).await;
        assert!(auto_pairs.is_empty(), "captura automática em skeleton deve ser descartada sem gerar falso positivo");
        assert!(visual.store.list("auto-s").is_empty());
        assert!(!dir.path().join(crate::store::folder("auto-s")).exists());

        b.settle_reply = None;
        assert_eq!(visual.before_with_wait(&b, "tool-s", Origin::Tool, None, Some("179 convênios"), None).await, Ok(Some(PAGE.to_owned())));
        b.settle_reply = Some(r#"{"ready":false,"loading":true,"wait_matched":false,"text_len":35,"waited_ms":10000}"#.into());
        let tool_pairs = visual.after(&b, "tool-s", Origin::Tool, None).await;
        assert!(matches!(tool_pairs.as_slice(), [Err(msg)] if msg.contains("skeleton") && msg.contains("preservado")), "{tool_pairs:?}");
        assert!(visual.has_pending("tool-s"), "o before da tool deve permanecer pendente para nova tentativa");
        assert!(visual.store.list("tool-s").is_empty(), "nenhum par de skeleton gravado no store");

        // Na tentativa seguinte, com a tela já carregada, fecha o par normalmente usando o mesmo before.
        b.settle_reply = Some(r#"{"ready":true,"loading":false,"wait_matched":true,"text_len":620,"waited_ms":720}"#.into());
        let retry_pairs = visual.after(&b, "tool-s", Origin::Tool, None).await;
        assert!(matches!(retry_pairs.as_slice(), [Ok(_)]), "{retry_pairs:?}");
        assert!(visual.has_pending("tool-s"), "fica a repetição: o after pode ser chamado de novo contra o mesmo antes");
        assert_eq!(visual.store.list("tool-s").len(), 1);
    }

    #[test]
    fn parse_settle_handles_spa_suffix_and_fails_closed_on_undefined() {
        let with_suffix = r#"ok: "{\"ready\":false,\"loading\":true,\"wait_matched\":false,\"text_len\":10,\"waited_ms\":500}" — a página foi para http://localhost:3000/x"#;
        let parsed = parse_settle(with_suffix);
        assert!(!parsed.ready && parsed.loading && !parsed.wait_matched && parsed.waited_ms == 500);

        let redirected = "ok: undefined — a página foi para http://localhost:3000/login";
        assert!(!parse_settle(redirected).ready, "contexto destruído por redirect não pode dar fail-open");
    }

    #[tokio::test]
    async fn auto_skeleton_before_is_skipped_and_inflight_network_or_wait_for_change_are_enforced() {
        let (_dir, visual, mut b) = setup();
        // Captura automática em skeleton não grava `before` pendente nem publica falso positivo.
        b.before_loading = true;
        assert_eq!(visual.before(&b, "auto-skel", Origin::Auto, None, None).await, Ok(None));
        assert!(!visual.has_pending("auto-skel"));
        b.before_loading = false;

        // `before` explícito anterior com outro `wait_for` é validado e recapturado ao trocar `wait_for`.
        assert_eq!(visual.before_with_wait(&b, "tool-w", Origin::Tool, None, None, None).await, Ok(Some(PAGE.to_owned())));
        b.settle_reply = Some(r#"{"ready":false,"loading":false,"wait_matched":false,"doc_ready":true,"text_len":200,"waited_ms":10000}"#.into());
        let err = visual.before_with_wait(&b, "tool-w", Origin::Tool, None, Some("css=#loaded"), None).await.unwrap_err();
        assert!(err.contains("wait_for"), "{err}");

        // Requisição pendente no `wait --idle` sem `wait_for` retorna `NotReady` e preserva o `before`.
        b.settle_reply = None;
        assert_eq!(visual.before_with_wait(&b, "tool-net", Origin::Tool, None, None, None).await, Ok(Some(PAGE.to_owned())));
        b.wait_idle_timeout = true;
        let pairs = visual.after(&b, "tool-net", Origin::Tool, None).await;
        assert!(matches!(pairs.as_slice(), [Err(msg)] if msg.contains("requisições de rede pendentes") && msg.contains("preservado")), "{pairs:?}");
        assert!(visual.has_pending("tool-net"));

        // Requisição iniciada durante o `eval` (reportada pelo `build_settle_js`) também gera `NotReady`.
        b.wait_idle_timeout = false;
        b.settle_reply = Some(r#"{"ready":false,"loading":false,"wait_matched":true,"doc_ready":true,"network_busy":true,"text_len":200,"waited_ms":8000}"#.into());
        let pairs_eval_net = visual.after(&b, "tool-net", Origin::Tool, None).await;
        assert!(matches!(pairs_eval_net.as_slice(), [Err(msg)] if msg.contains("requisições de rede pendentes") && msg.contains("preservado")), "{pairs_eval_net:?}");

        // Finalização `Origin::Auto` sobre um `before` de `Origin::Tool` com `before_loading = true` nunca ativa `ignoreLoading=true`.
        b.settle_reply = None;
        b.before_loading = true;
        assert_eq!(visual.before_with_wait(&b, "tool-auto-finish", Origin::Tool, None, None, None).await, Ok(Some(PAGE.to_owned())));
        b.calls.lock().unwrap().clear();
        b.settle_reply = Some(r#"{"ready":false,"loading":true,"wait_matched":true,"doc_ready":true,"network_busy":false,"text_len":20,"waited_ms":8000}"#.into());
        let auto_finish = visual.after(&b, "tool-auto-finish", Origin::Auto, None).await;
        assert!(auto_finish.is_empty(), "finalização automática em skeleton deve descartar mesmo com before de tool");
        let settle_js = b.calls.lock().unwrap().iter().find(|c| c.starts_with("new Promise(resolve=>")).cloned().unwrap();
        assert!(settle_js.contains("ignoreLoading=false"), "Origin::Auto não pode passar ignoreLoading=true");
        assert!(settle_js.contains("origFetch") && settle_js.contains("origXhrSend"), "settle deve acompanhar fetch/XHR em voo");
    }
}
