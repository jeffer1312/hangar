//! O fluxo dos prints: o antes da página local antes da primeira edição, o depois no fim do turno, e o texto que volta
//! ao agente. O navegador é do servidor (trait `Browser`); aqui ficam o pendente, a ordem dos passos e a página local.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::store::{Pair, Store};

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

/// Para animações, transições, rolagem suave e o cursor piscando, e devolve a rolagem.
const FREEZE: &str = "(()=>{const id='hangar-visual-freeze';if(!document.getElementById(id)){const s=document.createElement('style');s.id=id;\
s.textContent='*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important;scroll-behavior:auto!important}';\
document.documentElement.appendChild(s)}return JSON.stringify({x:scrollX,y:scrollY})})()";
/// Devolve à página as animações e o cursor depois do print: ela continua sendo a da pessoa.
const UNFREEZE: &str = "document.getElementById('hangar-visual-freeze')?.remove()";
/// Fontes carregadas e um respiro. Sem quadro de animação: aba escondida não desenha quadros e a espera não acabaria.
const SETTLE: &str = "new Promise(r=>(document.fonts?document.fonts.ready:Promise.resolve()).then(()=>setTimeout(r,400))).then(()=>true)";

#[derive(Clone, Debug)]
struct Pending {
    id: String,
    url: String,
    x: f64,
    y: f64,
    source: &'static str,
    created_at: u64,
}

/// De onde veio o pedido de antes: o automático só vale com o interruptor da conversa ligado e página local.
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

/// A porta de uma página http(s) e se o host dela é a própria máquina (loopback, `localhost`, `0.0.0.0`).
fn page_host(url: &str) -> Option<(bool, u16)> {
    let (scheme, host, port, _) = parts(url)?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| {
        let ip = match ip { std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, std::net::IpAddr::V4), v4 => v4 };
        ip.is_loopback() || ip.is_unspecified()
    });
    Some((loopback, port.unwrap_or(if scheme == "http" { 80 } else { 443 })))
}

/// Endereço de página local: loopback, ou porta em que um processo da sessão escuta.
pub fn local_page(url: &str, session_ports: &[u16]) -> bool {
    page_host(url).is_some_and(|(loopback, port)| loopback || session_ports.contains(&port))
}

pub struct Visual {
    pub store: Arc<Store>,
    pending: Mutex<HashMap<String, Vec<Pending>>>,
    seq: AtomicU64,
}

impl Visual {
    pub fn new(root: std::path::PathBuf) -> Self { Self { store: Arc::new(Store::new(root)), pending: Mutex::default(), seq: AtomicU64::new(0) } }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<Pending>>> { self.pending.lock().unwrap_or_else(PoisonError::into_inner) }

    pub fn has_pending(&self, name: &str) -> bool { self.pending().get(name).is_some_and(|p| !p.is_empty()) }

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
        let mut pending = self.pending();
        if let Some(left) = pending.remove(old) { pending.insert(new.to_owned(), left); }
        Ok(moved)
    }

    /// Turno novo: o antes que sobrou de um turno interrompido sai.
    pub fn reset(&self, name: &str) {
        let left = self.pending().remove(name).unwrap_or_default();
        for p in left { let _ = self.store.discard(name, &p.id); }
    }

    async fn frozen(&self, b: &dyn Browser, name: &str) -> Result<(f64, f64), String> {
        let answer = b.verb(name, "eval", &[FREEZE.into()]).await?;
        let v: serde_json::Value = serde_json::from_str(&ok_value(&answer).unwrap_or_default()).unwrap_or_default();
        Ok((v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0)))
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
        if let Some(url) = url { b.verb(name, "goto", &[url.to_owned()]).await?; }
        let current = match b.verb(name, "url", &[]).await {
            Ok(answer) => normal(&ok_value(&answer).unwrap_or_default()),
            Err(_) if origin == Origin::Auto => return Ok(None),
            Err(e) => return Err(e),
        };
        if origin == Origin::Auto {
            // A lista das portas só é lida quando o host não é a própria máquina.
            let local = match page_host(&current) {
                Some((true, _)) => true,
                Some((false, _)) => local_page(&current, &b.session_ports(name).await),
                None => false,
            };
            if !local { return Ok(None) }
        }
        if self.pending().get(name).is_some_and(|p| p.iter().any(|p| p.url == current)) { return Ok(Some(current)) }
        let (x, y) = self.frozen(b, name).await?;
        let id = format!("{}-{}", now_ms(), self.seq.fetch_add(1, Ordering::Relaxed));
        let path = self.store.file(name, &id, "before").map_err(|e| e.to_string())?;
        let shot = self.shot(b, name, &path).await;
        let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
        if let Err(e) = shot { let _ = self.store.discard(name, &id); return Err(e) }
        let source = if origin == Origin::Auto { "auto" } else { "tool" };
        // Desistência e registro sob a mesma trava: quem desistiu depois daqui já tinha o print de antes da edição.
        let mut pending = self.pending();
        if abandon.is_some_and(|a| a.load(Ordering::Acquire)) {
            drop(pending);
            self.store.discard(name, &id).map_err(|e| format!("print de antes abandonado ficou no disco: {e}"))?;
            return Ok(None)
        }
        pending.entry(name.to_owned()).or_default().push(Pending { id, url: current.clone(), x, y, source, created_at: now_ms() });
        Ok(Some(current))
    }

    /// Print de depois de cada antes da sessão (só o de `url`, quando dado): mesma página, mesma rolagem.
    pub async fn after(&self, b: &dyn Browser, name: &str, url: Option<&str>) -> Vec<Result<Pair, String>> {
        let taken: Vec<Pending> = {
            let mut all = self.pending();
            let list = all.entry(name.to_owned()).or_default();
            let (now, keep): (Vec<_>, Vec<_>) = list.drain(..).partition(|p| url.is_none_or(|u| p.url == normal(u)));
            *list = keep;
            now
        };
        let mut out = Vec::new();
        for p in taken {
            let done = self.finish(b, name, &p).await;
            if done.is_err() { let _ = self.store.discard(name, &p.id); }
            out.push(done);
        }
        if out.iter().any(Result::is_ok) { b.announce(name); }
        out
    }

    async fn finish(&self, b: &dyn Browser, name: &str, p: &Pending) -> Result<Pair, String> {
        let current = b.verb(name, "url", &[]).await.ok().and_then(|a| ok_value(&a)).map(|u| normal(&u)).unwrap_or_default();
        if current == p.url { b.verb(name, "reload", &[]).await?; } else { b.verb(name, "goto", &[p.url.clone()]).await?; }
        b.verb(name, "eval", &[SETTLE.into()]).await?;
        // Congela antes de rolar: a rolagem suave da página levaria o print para o meio do caminho.
        self.frozen(b, name).await?;
        b.verb(name, "eval", &[format!("scrollTo({{left:{},top:{},behavior:'instant'}})", p.x, p.y)]).await?;
        let shot = self.shot(b, name, &self.store.file(name, &p.id, "after").map_err(|e| e.to_string())?).await;
        let _ = b.verb(name, "eval", &[UNFREEZE.into()]).await;
        shot?;
        let (store, name, p) = (self.store.clone(), name.to_owned(), p.clone());
        tokio::task::spawn_blocking(move || store.complete(&name, &p.id, &p.url, p.source, p.created_at))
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
        assert!(!local_page("https://github.com/", &[]));
        assert!(!local_page("file:///tmp/x.html", &[]));
        assert!(!local_page("about:blank", &[]));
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
