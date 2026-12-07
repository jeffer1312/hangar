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

/// Para animações, transições, rolagem suave e o cursor piscando (inclusive nos shadow roots do Next.js para o selo
/// não mudar de largura entre a medição e o print), e devolve a rolagem, o tamanho da viewport e as caixas (com folga
/// para sombra) do selo flutuante de dev do Next.js (sem incluir diálogos de erro em tela cheia) para entrarem como
/// máscara automática na comparação.
const FREEZE: &str = "(()=>{const id='hangar-visual-freeze',\
css='*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important;scroll-behavior:auto!important}',\
freeze=(box,root)=>{if(!box||!root||root.getElementById(id))return;const s=document.createElement('style');s.id=id;s.textContent=css;box.appendChild(s)};\
freeze(document.documentElement,document);\
const sel='#__next-build-watcher,[data-nextjs-toast],[data-next-badge-root],[data-next-badge]',pad=14,vw=innerWidth,vh=innerHeight,masks=[],\
add=el=>{const cs=getComputedStyle(el);if(cs.display==='none'||cs.visibility==='hidden')return;\
const r=el.getBoundingClientRect();if(r.width<=0||r.height<=0)return;\
const x=Math.max(0,r.left-pad),y=Math.max(0,r.top-pad),x2=Math.min(vw,r.right+pad),y2=Math.min(vh,r.bottom+pad);\
if(x2>x&&y2>y)masks.push([x,y,x2-x,y2-y])},\
pick=root=>{if(!root)return;for(const el of root.querySelectorAll(sel)){if(el.shadowRoot){freeze(el.shadowRoot,el.shadowRoot);\
for(const c of el.shadowRoot.querySelectorAll('*:not(style):not(script)'))add(c)}add(el)}};\
pick(document);for(const p of document.querySelectorAll('nextjs-portal')){freeze(p.shadowRoot,p.shadowRoot);pick(p.shadowRoot)}\
return JSON.stringify({x:scrollX,y:scrollY,vw,vh,masks})})()";
/// Devolve à página as animações e o cursor depois do print (incluindo shadow roots do Next.js): ela continua sendo a da pessoa.
const UNFREEZE: &str = "(()=>{const id='hangar-visual-freeze',\
sel='#__next-build-watcher,[data-nextjs-toast],[data-next-badge-root],[data-next-badge]',\
drop=root=>root?.getElementById(id)?.remove(),\
walk=root=>{if(!root)return;drop(root);for(const el of root.querySelectorAll(sel))drop(el.shadowRoot)};\
walk(document);for(const p of document.querySelectorAll('nextjs-portal'))walk(p.shadowRoot)})()";
/// Fontes carregadas e um respiro. Sem quadro de animação: aba escondida não desenha quadros e a espera não acabaria.
const SETTLE: &str = "new Promise(r=>(document.fonts?document.fonts.ready:Promise.resolve()).then(()=>setTimeout(r,400))).then(()=>true)";

#[derive(Clone, Debug)]
struct Pending {
    id: String,
    url: String,
    x: f64,
    y: f64,
    masks: ViewportMasks,
    source: &'static str,
    created_at: u64,
    /// A vida do nome no Store quando o antes começou; o par só é publicado nela.
    life: u64,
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
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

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
/// porta não basta: um site de fora na mesma porta não é a página da sessão.
pub fn local_page(url: &str, session_ports: &[u16]) -> bool {
    page_host(url).is_some_and(|(host, port)| host == Host::Loopback || (host == Host::Lan && session_ports.contains(&port)))
}

pub struct Visual {
    pub store: Arc<Store>,
    turns: Mutex<Turns>,
    seq: AtomicU64,
}

impl Visual {
    pub fn new(root: std::path::PathBuf) -> Self { Self { store: Arc::new(Store::new(root)), turns: Mutex::default(), seq: AtomicU64::new(0) } }

    fn turns(&self) -> std::sync::MutexGuard<'_, Turns> { self.turns.lock().unwrap_or_else(PoisonError::into_inner) }

    pub fn has_pending(&self, name: &str) -> bool { self.turns().pending.get(name).is_some_and(|p| !p.is_empty()) }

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
        turns.turn.remove(old);
        if let Some(mut left) = turns.pending.remove(old) {
            for p in &mut left { p.life = life; }
            turns.pending.insert(new.to_owned(), left);
        }
        Ok(moved)
    }

    /// Turno novo: o antes que sobrou de um turno interrompido sai, e o que ainda está em voo não fica pendente.
    pub fn reset(&self, name: &str) {
        let left = {
            let mut turns = self.turns();
            turns.turn.remove(name);
            turns.pending.remove(name).unwrap_or_default()
        };
        for p in left { let _ = self.store.discard(name, &p.id); }
    }

    async fn frozen(&self, b: &dyn Browser, name: &str) -> Result<(f64, f64, ViewportMasks), String> {
        let answer = b.verb(name, "eval", &[FREEZE.into()]).await?;
        let v: serde_json::Value = serde_json::from_str(&ok_value(&answer).unwrap_or_default()).unwrap_or_default();
        let rects = v["masks"].as_array().map(|arr| {
            arr.iter().filter_map(|item| {
                let a = item.as_array()?;
                (a.len() == 4).then(|| Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?, a[3].as_f64()?])).flatten()
            }).collect()
        }).unwrap_or_default();
        let masks = ViewportMasks { width: v["vw"].as_f64().unwrap_or(0.0), height: v["vh"].as_f64().unwrap_or(0.0), rects };
        Ok((v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0), masks))
    }

    async fn shot(&self, b: &dyn Browser, name: &str, path: &std::path::Path) -> Result<(), String> {
        if let Some(dir) = path.parent() { tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?; }
        b.verb(name, "shot", &[path.display().to_string()]).await.map(|_| ())
    }

    /// Print de antes da página aberta (ou de `url`, que a tool abre antes). `Ok(None)`: nada a capturar agora.
    /// `abandon`: quem pediu já desistiu (prazo do hook); o print sai, a página descongela, mas o par não fica pendente.
    pub async fn before(&self, b: &dyn Browser, name: &str, origin: Origin, url: Option<&str>, abandon: Option<Arc<AtomicBool>>)
        -> Result<Option<String>, String> {
        if origin == Origin::Auto && (!self.store.enabled(name) || self.has_pending(name)) { return Ok(None) }
        let (turn, life) = (self.turn(name), self.store.life(name));
        if let Some(url) = url { b.verb(name, "goto", &[url.to_owned()]).await?; }
        let current = match b.verb(name, "url", &[]).await {
            Ok(answer) => normal(&ok_value(&answer).unwrap_or_default()),
            Err(_) if origin == Origin::Auto => return Ok(None),
            Err(e) => return Err(e),
        };
        if origin == Origin::Auto {
            // A lista das portas só é lida quando o host não é a própria máquina.
            let local = match page_host(&current) {
                Some((Host::Loopback, _)) => true,
                Some((Host::Lan, _)) => local_page(&current, &b.session_ports(name).await),
                Some((Host::Other, _)) | None => false,
            };
            if !local { return Ok(None) }
        }
        {
            let mut turns = self.turns();
            if let Some(p) = turns.pending.get_mut(name).and_then(|l| l.iter_mut().find(|p| p.url == current)) {
                // Pedido explícito sobre um antes automático: o par passa a ser da tool e não some com 0% no Stop.
                if origin == Origin::Tool { p.source = "tool"; }
                return Ok(Some(current))
            }
        }
        let id = format!("{}-{}", now_ms(), self.seq.fetch_add(1, Ordering::Relaxed));
        let path = self.store.file(name, &id, "before").map_err(|e| e.to_string())?;
        let (x, y, masks) = self.frozen(b, name).await?;
        let shot = self.shot(b, name, &path).await;
        let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
        if let Err(e) = shot { let _ = self.store.discard(name, &id); return Err(e) }
        let source = if origin == Origin::Auto { "auto" } else { "tool" };
        // Desistência, vez e registro sob a mesma trava: quem desistiu depois daqui já tinha o print de antes da edição.
        let mut turns = self.turns();
        let stale = turns.turn.get(name) != Some(&turn);
        if stale || abandon.is_some_and(|a| a.load(Ordering::Acquire)) {
            drop(turns);
            self.store.discard(name, &id).map_err(|e| format!("print de antes abandonado ficou no disco: {e}"))?;
            if stale {
                self.store.drop_empty(name);
                if origin == Origin::Tool { return Err("a sessão começou outro turno, fechou ou trocou de nome durante o print de antes".into()) }
            }
            return Ok(None)
        }
        turns.pending.entry(name.to_owned()).or_default().push(Pending { id, url: current.clone(), x, y, masks, source, created_at: now_ms(), life });
        Ok(Some(current))
    }

    /// Print de depois de cada antes da sessão (só o de `url`, quando dado): mesma página, mesma rolagem.
    /// Na captura automática (`Origin::Auto`), pares sem mudança (0%, sem regiões) são descartados sem gravar nem avisar.
    pub async fn after(&self, b: &dyn Browser, name: &str, origin: Origin, url: Option<&str>) -> Vec<Result<Pair, String>> {
        let taken: Vec<Pending> = {
            let mut turns = self.turns();
            let list = turns.pending.entry(name.to_owned()).or_default();
            let (now, keep): (Vec<_>, Vec<_>) = list.drain(..).partition(|p| url.is_none_or(|u| p.url == normal(u)));
            *list = keep;
            now
        };
        let mut out = Vec::new();
        for p in taken {
            let keep_unchanged = origin == Origin::Tool || p.source == "tool";
            match self.finish(b, name, &p, keep_unchanged).await {
                Ok(Some(pair)) => out.push(Ok(pair)),
                Ok(None) => {}
                Err(error) => {
                    let _ = self.store.discard(name, &p.id);
                    self.store.drop_empty(name);
                    out.push(Err(error));
                }
            }
        }
        if out.iter().any(Result::is_ok) { b.announce(name); }
        out
    }

    async fn finish(&self, b: &dyn Browser, name: &str, p: &Pending, keep_unchanged: bool) -> Result<Option<Pair>, String> {
        let current = b.verb(name, "url", &[]).await.ok().and_then(|a| ok_value(&a)).map(|u| normal(&u)).unwrap_or_default();
        if current == p.url { b.verb(name, "reload", &[]).await?; } else { b.verb(name, "goto", std::slice::from_ref(&p.url)).await?; }
        b.verb(name, "eval", &[SETTLE.into()]).await?;
        let path = self.store.file(name, &p.id, "after").map_err(|e| e.to_string())?;
        // Congela antes de rolar: a rolagem suave da página levaria o print para o meio do caminho.
        let (_, _, after_masks) = self.frozen(b, name).await?;
        // Descongela também quando a rolagem falha: a página continua sendo a da pessoa.
        let scroll = format!("scrollTo({{left:{},top:{},behavior:'instant'}})", p.x, p.y);
        let shot = match b.verb(name, "eval", &[scroll]).await { Ok(_) => self.shot(b, name, &path).await, Err(e) => Err(e) };
        let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
        shot?;
        let (store, name, p) = (self.store.clone(), name.to_owned(), p.clone());
        tokio::task::spawn_blocking(move || {
            let meta = CompleteMeta { id: &p.id, url: &p.url, source: p.source, created_at: p.created_at, life: p.life,
                before_masks: &p.masks, after_masks: &after_masks };
            store.complete_captured(&name, meta, keep_unchanged)
        })
        .await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
    }

    /// O texto que volta ao agente: quanto mudou e onde está a imagem da diferença.
    pub fn report(&self, name: &str, pairs: &[Result<Pair, String>]) -> Option<String> {
        let mut lines = Vec::new();
        for pair in pairs {
            match pair {
                Ok(pair) => {
                    let diff = self.store.file(name, &pair.id, "diff").map(|p| p.display().to_string()).unwrap_or_default();
                    lines.push(format!("- {}: {} da tela mudou em {} região(ões). Diferença: {diff}", pair.url, percent(pair.changed), pair.regions.len()));
                }
                Err(e) => lines.push(format!("- o print de depois falhou: {e}")),
            }
        }
        if lines.is_empty() { return None }
        Some(format!("[hangar] Prints de antes e depois da página aberta no navegador desta sessão:\n{}\nNa imagem da diferença, rosa são os pixels \
que mudaram e as caixas vermelhas, as regiões. Confira com Read se a tela mudou só onde devia; se sim, encerre sem repetir este aviso.",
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
        hook: Mutex<Option<(&'static str, Hook)>>,
    }

    impl Browser for Fake {
        fn verb<'a>(&'a self, _name: &'a str, verb: &'a str, args: &'a [String]) -> Fut<'a, Result<String, String>> {
            Box::pin(async move {
                let arg = args.first().cloned().unwrap_or_default();
                self.calls.lock().unwrap().push(if verb == "eval" { arg.clone() } else { verb.to_owned() });
                let answer = match verb {
                    "url" => Ok(format!("ok: {}", serde_json::to_string(PAGE).unwrap())),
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
                        let payload = serde_json::json!({"x": 0, "y": 0, "vw": 100, "vh": 50, "masks": [[0, 34, 44, 16]]});
                        Ok(format!("ok: {}", serde_json::to_string(&payload.to_string()).unwrap()))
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
}
