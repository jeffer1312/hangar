//! O proxy de um comando do agente que usa uma senha do cofre. O comando recebe um valor provisório, e a senha real só
//! entra, aqui, nos cabeçalhos dos pedidos HTTPS ao site da entrada, com o certificado dele conferido.
//!
//! Um proxy por comando, em 127.0.0.1, que morre com ele. Os outros sites passam por um túnel cego. A autoridade que
//! assina o certificado do site vive na memória: só a parte pública vai a arquivo, para o comando confiar nela.
//! As regras portadas do Varlock e a licença delas estão em `LICENSE-varlock`.
#![forbid(unsafe_code)]

mod ca;
mod placeholder;
mod scrub;
mod serve;
#[cfg(test)]
mod tests;

use std::{collections::BTreeSet, ffi::OsString, io, net::{IpAddr, SocketAddr}, path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}}, time::Duration};

use zeroize::Zeroizing;

/// O site que recebe a senha: o host da entrada, os subdomínios dele e a porta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site { host: String, port: u16 }

impl Site {
    /// `None` quando o proxy não serve ao endereço: sem host, `http://`, que não tem certificado para conferir, ou esta
    /// própria máquina, que os programas procuram sem proxy.
    pub fn parse(url: &str) -> Option<Self> {
        let url = url.trim();
        let full = if url.contains("://") { url.to_owned() } else { format!("https://{url}") };
        let parsed = reqwest::Url::parse(&full).ok().filter(|u| u.scheme() == "https")?;
        let host = host_name(parsed.host_str()?)?;
        if host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) { return None; }
        let host = host.strip_prefix("www.").filter(|h| h.contains('.')).unwrap_or(&host).to_owned();
        Some(Self { host, port: parsed.port_or_known_default().unwrap_or(443) })
    }

    fn covers(&self, host: &str, port: u16) -> bool {
        port == self.port && (host == self.host || host.strip_suffix(&self.host).is_some_and(|sub| sub.ends_with('.')))
    }

    /// As exceções da sessão, sem as que tirariam o site ou um subdomínio dele do proxy.
    fn no_proxy(&self, session: &[(OsString, OsString)]) -> String {
        let mut kept = vec!["localhost", "127.0.0.1", "::1"];
        let own = session.iter().filter(|(k, _)| k == "NO_PROXY" || k == "no_proxy").filter_map(|(_, v)| v.to_str());
        for rule in own.flat_map(|v| v.split([',', ' '])).filter(|rule| !rule.is_empty()) {
            if !kept.contains(&rule) && !self.escapes(rule) { kept.push(rule); }
        }
        kept.join(",")
    }

    /// Os programas leem a regra de jeitos diferentes: na dúvida (curinga, faixa de IP com o site em IP), ela cai.
    fn escapes(&self, rule: &str) -> bool {
        let rule = rule.to_ascii_lowercase();
        if rule.contains('/') { return self.host.parse::<IpAddr>().is_ok(); }
        let name = rule.trim_start_matches(['*', '.']);
        let name = if name.parse::<IpAddr>().is_ok() { name } else { name.rsplit_once(':').map_or(name, |(host, _)| host).trim_matches(['[', ']']) };
        let within = |inner: &str, outer: &str| inner == outer || inner.strip_suffix(outer).is_some_and(|sub| sub.ends_with('.'));
        name.is_empty() || name.contains('*') || within(&self.host, name) || within(name, &self.host)
    }
}

/// Só IP ou nome de host, em minúsculas. `a.com/.site.com` termina como o site e, numa URL, é outro: todo nome que vem do
/// comando passa por aqui antes de ser comparado.
fn host_name(raw: &str) -> Option<String> {
    let host = raw.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    let named = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    (named || host.parse::<IpAddr>().is_ok()).then_some(host)
}

/// Por que o proxy não leva esta senha, ou não funciona neste ambiente.
pub fn unfit(secret: &str, env: &[(OsString, OsString)]) -> Option<&'static str> {
    if secret.bytes().any(|b| b.is_ascii_control()) { return Some("a senha tem mais de uma linha e não cabe num cabeçalho"); }
    let own = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"];
    env.iter().any(|(k, v)| !v.is_empty() && own.iter().any(|name| k == name)).then_some("a sessão já sai para a internet por outro proxy")
}

/// O que o proxy viu, para explicar um comando que não funcionou. Nada aqui é segredo.
#[derive(Default)]
struct Seen {
    injected: AtomicUsize,
    in_url: AtomicBool,
    in_body: AtomicBool,
    client_refused: AtomicBool,
    site_unverified: AtomicBool,
    site_down: AtomicBool,
    /// Pedido que chegou ao site sem o valor num cabeçalho que o leve.
    without: AtomicBool,
    upgrade: AtomicBool,
    others: Mutex<BTreeSet<String>>,
}

struct Shared {
    site: Site,
    secret: Zeroizing<String>,
    placeholder: String,
    ca: ca::Authority,
    upstream: reqwest::Client,
    seen: Seen,
}

pub struct CommandProxy {
    shared: Arc<Shared>,
    addr: SocketAddr,
    bundle: ca::Bundle,
    accept: tokio::task::JoinHandle<()>,
}

impl Drop for CommandProxy {
    fn drop(&mut self) {
        // As conexões são tarefas da própria tarefa de aceitar: caem com ela.
        self.accept.abort();
    }
}

impl CommandProxy {
    /// `extra_roots`: arquivos de certificados que o ambiente da sessão já usava e que o comando não pode perder.
    ///
    /// # Errors
    /// Porta, certificado ou arquivo que não abriu. Quem chama não roda o comando com a senha real no lugar.
    pub async fn start(site: Site, secret: &Zeroizing<String>, extra_roots: Vec<PathBuf>) -> io::Result<Self> {
        Self::with_client(site, secret, extra_roots, reqwest::Client::builder()).await
    }

    async fn with_client(site: Site, secret: &Zeroizing<String>, extra_roots: Vec<PathBuf>, client: reqwest::ClientBuilder) -> io::Result<Self> {
        let upstream = client.redirect(reqwest::redirect::Policy::none()).referer(false).http1_only()
            .connect_timeout(Duration::from_secs(15)).build().map_err(io::Error::other)?;
        let ca = ca::Authority::new().map_err(io::Error::other)?;
        let pem = ca.pem();
        let bundle = tokio::task::spawn_blocking(move || ca::write_bundle(&pem, &extra_roots)).await.map_err(io::Error::other)??;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let (addr, placeholder) = (listener.local_addr()?, placeholder::make(secret)?);
        let shared = Arc::new(Shared { site, secret: secret.clone(), placeholder, ca, upstream, seen: Seen::default() });
        let accept = tokio::spawn(serve::accept(listener, shared.clone()));
        Ok(Self { shared, addr, bundle, accept })
    }

    /// O que o comando recebe no lugar da senha.
    pub fn placeholder(&self) -> &str { &self.shared.placeholder }

    /// As variáveis que levam cada programa ao proxy e fazem ele confiar no certificado daqui. `session`: o ambiente que
    /// elas completam, com as exceções de proxy que ele já tinha.
    pub fn env(&self, session: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
        let proxy = format!("http://{}", self.addr);
        let direct = self.shared.site.no_proxy(session);
        let mut env: Vec<(OsString, OsString)> = [("HTTPS_PROXY", proxy.as_str()), ("https_proxy", &proxy), ("NO_PROXY", &direct), ("no_proxy", &direct),
            ("NODE_USE_ENV_PROXY", "1")].into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        env.extend(CA_VARS.iter().map(|name| (OsString::from(name), self.bundle.0.clone().into_os_string())));
        env
    }

    /// Por que a senha não chegou ao site; `None` quando ela foi e nenhum pedido ficou sem ela.
    pub fn note(&self) -> Option<String> {
        let seen = &self.shared.seen;
        let is = |flag: &AtomicBool| flag.load(Ordering::Relaxed);
        let injected = seen.injected.load(Ordering::Relaxed) > 0;
        if injected && !is(&seen.in_url) && !is(&seen.in_body) { return None; }
        let site = if self.shared.site.port == 443 { self.shared.site.host.clone() } else { format!("{}:{}", self.shared.site.host, self.shared.site.port) };
        let others = seen.others.lock().unwrap_or_else(|e| e.into_inner()).iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        let why = if is(&seen.in_url) { "a senha ia no endereço do pedido".into() }
            else if is(&seen.in_body) { "a senha ia no corpo do pedido".into() }
            else if is(&seen.site_unverified) { format!("o certificado de {site} não passou na conferência") }
            else if is(&seen.site_down) { format!("{site} não respondeu") }
            else if is(&seen.upgrade) { "o proxy não atende WebSocket".into() }
            else if is(&seen.without) { format!("o pedido chegou a {site} sem ela num cabeçalho de autenticação, ou o comando a usou para calcular outro valor") }
            else if is(&seen.client_refused) { "o programa não aceitou o certificado do proxy do Hangar".into() }
            else if !others.is_empty() { format!("o comando falou com {others}, e o site da entrada é {site}; se a API é uma dessas, o dono corrige o site") }
            else { format!("nenhum pedido HTTPS a {site} passou pelo proxy") };
        let what = if injected { "um dos pedidos foi sem a senha real" } else { "a senha real não foi usada" };
        Some(format!("{what}: {why}. O comando recebeu um valor provisório, que só vale durante ele, e a senha só entra em cabeçalho de pedido HTTPS \
a {site}. {RAW_HINT}"))
    }
}

/// O que o dono faz quando o proxy não serve.
pub const RAW_HINT: &str = "Se o comando precisa dela de outro jeito, peça ao dono para ligar \"Entregar a senha real aos comandos\" nesta entrada, em \
Configurações › Cofre";

/// Cada programa procura os certificados numa variável.
const CA_VARS: &[&str] = &["SSL_CERT_FILE", "CURL_CA_BUNDLE", "REQUESTS_CA_BUNDLE", "PIP_CERT", "GIT_SSL_CAINFO", "NODE_EXTRA_CA_CERTS", "DENO_CERT",
    "AWS_CA_BUNDLE", "CARGO_HTTP_CAINFO"];

/// Os arquivos de certificados que um ambiente já aponta, para `extra_roots`.
pub fn roots_in(env: &[(OsString, OsString)]) -> Vec<PathBuf> {
    let found: BTreeSet<&Path> = env.iter().filter(|(k, v)| CA_VARS.iter().any(|name| k == name) && !v.is_empty()).map(|(_, v)| Path::new(v)).collect();
    found.into_iter().map(Path::to_owned).collect()
}
