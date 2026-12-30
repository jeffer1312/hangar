//! O pacote pesado por dentro do SSH que a pessoa já usa com a outra máquina, quando o endereço salvo não abre. O `ssh -W`
//! liga este processo direto ao Hangar de lá: nenhuma porta abre aqui, e a mesma conexão que provou quem é leva o pacote.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1::SendRequest;
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

use super::{CONNECT_TIMEOUT, Failed, PeerCfg, PeerClient, PeerError};

/// O `ssh` deste servidor, com o ambiente e os `Host` do `~/.ssh/config`.
#[derive(Clone, Debug)]
pub struct SshLogin { pub program: PathBuf, pub keygen: Option<PathBuf>, pub env: Vec<(String, String)>, pub hosts: Vec<String> }

/// Se o último exame achou o SSH, e quando.
pub(super) type Slot = Arc<tokio::sync::Mutex<Option<(Instant, bool)>>>;

/// As sessões de um grupo perguntam juntas e saem em seguida: um exame serve a todas.
const FOUND_FOR: Duration = Duration::from_secs(60);
/// Do `ssh` lançado à prova do Hangar de lá.
const LOGIN_IN: Duration = Duration::from_secs(10);
const SEARCH: Duration = Duration::from_secs(20);
const PROBE: Duration = Duration::from_secs(2);
const HOSTS: usize = 3;
/// Porta do Hangar de lá quando o endereço salvo passa pelo proxy do Tailscale.
const HANGAR_PORT: u16 = 8765;

const OPTIONS: [&str; 10] = ["BatchMode=yes", "StrictHostKeyChecking=yes", "ConnectTimeout=5", "ServerAliveInterval=15", "ServerAliveCountMax=3",
    "ControlMaster=no", "ControlPath=none", "ForwardAgent=no", "PermitLocalCommand=no", "LogLevel=ERROR"];

/// Nunca começa com `-`: o valor vai ao argv do `ssh`.
fn plain(host: &str) -> bool {
    host.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') && host.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// O que o `ssh -G` diz de um nome.
#[derive(Debug, PartialEq)]
struct Host { name: String, address: String, port: u16, proxied: bool, known_as: String, known_files: Vec<String> }

impl Host {
    fn read(name: &str, text: &str) -> Option<Self> {
        let field = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(' ')).map(str::trim).filter(|value| !value.is_empty() && *value != "none");
        let (address, port) = (field("hostname")?.to_owned(), field("port").and_then(|port| port.parse().ok()).unwrap_or(22));
        let known_as = field("hostkeyalias").map_or_else(|| if port == 22 { address.clone() } else { format!("[{address}]:{port}") }, str::to_owned);
        let known_files = ["userknownhostsfile", "globalknownhostsfile"].into_iter().filter_map(field).flat_map(str::split_whitespace).map(str::to_owned).collect();
        Some(Self { name: name.to_owned(), address, port, proxied: field("proxycommand").or(field("proxyjump")).is_some(), known_as, known_files })
    }

    /// A ordem de tentar: o nome da máquina, outro nome que aponta para o endereço dela, o próprio endereço. `None`: é outra.
    fn rank(&self, server: &str, address: Option<&str>) -> Option<u8> {
        let short = address.filter(|host| host.parse::<std::net::IpAddr>().is_err()).and_then(|host| host.split('.').next());
        let same = |name: Option<&str>| name.is_some_and(|name| name.eq_ignore_ascii_case(&self.name));
        if same(Some(server)) || same(short) { return Some(0); }
        if same(address) { return Some(2); }
        address.is_some_and(|address| address.eq_ignore_ascii_case(&self.address)).then_some(1)
    }

    async fn reachable(&self) -> bool {
        self.proxied || matches!(timeout(PROBE, TcpStream::connect((self.address.as_str(), self.port))).await, Ok(Ok(_)))
    }
}

/// O endereço salvo; `None`: é o do Connect, que não é a máquina, ou o desta.
fn address_of(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    let here = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    (!here && !by_connect(url)).then(|| host.to_owned())
}

fn by_connect(url: &reqwest::Url) -> bool { crate::classify(url.as_str()) == Some(hangar_telemetry::events::PeerKind::Connect) }

/// Onde o Hangar escuta, visto de dentro da outra máquina: o loopback ou só o endereço da rede.
fn targets(url: &reqwest::Url) -> Vec<String> {
    if url.scheme() != "http" { return vec![format!("127.0.0.1:{HANGAR_PORT}")]; }
    let port = url.port_or_known_default().unwrap_or(HANGAR_PORT);
    let mut out = vec![format!("127.0.0.1:{port}")];
    out.extend(address_of(url).filter(|host| plain(host)).map(|host| format!("{host}:{port}")));
    out
}

fn arguments(host: &str, target: &str) -> Vec<String> {
    let mut args: Vec<String> = OPTIONS.iter().flat_map(|option| ["-o".to_owned(), (*option).to_owned()]).collect();
    args.extend(["-W", target, "--", host].map(str::to_owned));
    args
}

impl SshLogin {
    fn command(&self, program: &PathBuf) -> Command {
        let mut command = Command::new(program);
        command.env_clear().envs(self.env.iter().map(|(key, value)| (key, value))).stdin(Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
    }

    async fn resolve(&self, name: &str) -> Option<Host> {
        let out = timeout(CONNECT_TIMEOUT, self.command(&self.program).args(["-G", "--", name]).output()).await.ok()?.ok()?;
        Host::read(name, &String::from_utf8_lossy(&out.stdout))
    }

    /// A chave da máquina já foi aceita. Sem `ssh-keygen` quem recusa é o próprio `ssh`.
    async fn knows(&self, host: &Host) -> bool {
        let Some(keygen) = &self.keygen else { return true };
        for file in &host.known_files {
            let found = self.command(keygen).args(["-F", &host.known_as, "-f", file]).stdout(Stdio::null()).stderr(Stdio::null()).status();
            if matches!(timeout(CONNECT_TIMEOUT, found).await, Ok(Ok(status)) if status.success()) { return true; }
        }
        false
    }

    /// Os nomes que levam a `server`, sem entrar em nenhum. O nome dela vale mesmo fora da lista: o `ssh` resolve `Include` e coringa.
    async fn candidates(&self, server: &str, address: Option<&str>) -> Vec<Host> {
        let mut names: Vec<&str> = Vec::new();
        for name in std::iter::once(server).chain(address).chain(self.hosts.iter().take(40).map(String::as_str)) {
            if plain(name) && !names.contains(&name) { names.push(name); }
        }
        let mut found = Vec::new();
        for name in names {
            let Some(host) = self.resolve(name).await else { continue };
            if let Some(rank) = host.rank(server, address) && self.knows(&host).await { found.push((rank, host)); }
        }
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, host)| host).take(HOSTS).collect()
    }
}

/// Uma conexão HTTP com o Hangar de lá. Solta, o `ssh` termina; e ele também sai sozinho se este processo morrer.
struct Wire { sender: SendRequest<Full<Bytes>>, target: String, _child: Option<Child> }

impl Wire {
    async fn over(io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, target: &str, child: Option<Child>) -> Result<Self, String> {
        let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.map_err(|error| error.to_string())?;
        tokio::spawn(conn);
        Ok(Self { sender, target: target.to_owned(), _child: child })
    }

    /// Entra em `host` e só devolve a conexão depois da prova. O texto do erro é o do `ssh`, quando ele disse algo.
    async fn open(login: &SshLogin, host: &str, target: &str, server: &str, token: &str) -> Result<Self, String> {
        let mut child = login.command(&login.program).args(arguments(host, target)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|error| error.to_string())?;
        let (Some(input), Some(output), Some(mut errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else { return Err("ssh sem entrada e saída".into()) };
        let said = Arc::new(Mutex::new(String::new()));
        let heard = said.clone();
        // Lido até o fim: com o cano cheio o `ssh` pararia.
        let listening = tokio::spawn(async move {
            let mut chunk = [0; 1024];
            while let Ok(read @ 1..) = errors.read(&mut chunk).await {
                let mut heard = heard.lock().unwrap_or_else(|e| e.into_inner());
                if heard.len() < 1024 { heard.push_str(&String::from_utf8_lossy(&chunk[..read])); }
            }
        });
        let mut wire = Self::over(tokio::io::join(output, input), target, Some(child)).await?;
        let failed = match timeout(LOGIN_IN, wire.proves(server, token)).await {
            Ok(Ok(true)) => return Ok(wire),
            Ok(Ok(false)) => "quem respondeu não é esta máquina".to_owned(),
            Ok(Err(error)) => error,
            Err(_) => "sem resposta no prazo".to_owned(),
        };
        let _ = timeout(Duration::from_secs(1), listening).await;
        let said = said.lock().unwrap_or_else(|e| e.into_inner());
        Err(if said.trim().is_empty() { failed } else { said.trim().to_owned() })
    }

    /// O Hangar do outro lado é `server` e tem a mesma senha, sem que ela saia daqui.
    async fn proves(&mut self, server: &str, token: &str) -> Result<bool, String> {
        let challenge = hangar_core::ids::random_hex(32);
        let (status, raw) = self.request(reqwest::Method::GET, &format!("/api/peers/prova?desafio={challenge}"), None, None, 16 * 1024).await?;
        let answer = serde_json::from_slice::<serde_json::Value>(&raw).unwrap_or_default();
        Ok(status.is_success() && answer["identificador"] == server && answer["prova"].as_str() == Some(crate::proof(token, &challenge, server, None).as_str()))
    }

    async fn request(&mut self, method: reqwest::Method, path: &str, token: Option<&str>, body: Option<(Bytes, &str)>, limit: usize) -> Result<(reqwest::StatusCode, Vec<u8>), String> {
        let text = |error: &dyn std::error::Error| super::chain(error);
        let (body, kind) = body.unwrap_or((Bytes::new(), "application/json"));
        let mut request = hyper::Request::builder().method(method).uri(path).header(hyper::header::HOST, &self.target).header(hyper::header::CONTENT_TYPE, kind);
        if let Some(token) = token { request = request.header(hyper::header::AUTHORIZATION, format!("Bearer {token}")); }
        let request = request.body(Full::new(body)).map_err(|error| text(&error))?;
        self.sender.ready().await.map_err(|error| text(&error))?;
        let answer = self.sender.send_request(request).await.map_err(|error| text(&error))?;
        let status = answer.status();
        let raw = Limited::new(answer.into_body(), limit).collect().await.map_err(|error| error.to_string())?.to_bytes();
        Ok((status, raw.to_vec()))
    }
}

/// O SSH de um envio: abre no primeiro pedido, reabre se cair e fecha com o cliente que o leva.
pub(super) struct SshRoute { server: String, login: SshLogin, held: tokio::sync::Mutex<Held> }

#[derive(Default)]
struct Held { wire: Option<Wire>, opened: bool, given_up: bool }

impl SshRoute {
    /// `None`: não é por aqui, e o pedido segue os caminhos comuns.
    pub(super) async fn send(&self, client: &PeerClient, server: &str, cfg: &PeerCfg, method: &reqwest::Method, path: &str, body: Option<(&[u8], &str)>, limit: usize, wait: Duration)
        -> Option<Result<(u16, Zeroizing<Vec<u8>>), PeerError>> {
        if server != self.server { return None; }
        let mut held = self.held.lock().await;
        if held.given_up { return None; }
        if held.wire.as_ref().is_none_or(|wire| wire.sender.is_closed()) {
            held.wire = client.wire(server, &self.login, cfg, held.opened).await;
            // Sem o Connect, o que já serviu uma vez é o único caminho: a repetição tenta de novo.
            held.given_up = held.wire.is_none() && (!held.opened || cfg.connect.is_some());
            held.opened |= held.wire.is_some();
        }
        let wire = held.wire.as_mut()?;
        let body = body.map(|(body, kind)| (Bytes::copy_from_slice(body), kind));
        let error = match timeout(wait, wire.request(method.clone(), path, Some(&cfg.token), body, limit)).await {
            Ok(Ok((status, raw))) if status.is_success() => return Some(Ok((status.as_u16(), Zeroizing::new(raw)))),
            Ok(Ok((status, raw))) => return Some(Err(Failed::refused(status, &raw, true).error)),
            Ok(Err(error)) => error,
            Err(_) => "sem resposta no prazo".into(),
        };
        held.wire = None;
        Some(Err(PeerError::Transport(format!("{server} inacessível por SSH: {error}"))))
    }
}

impl PeerClient {
    /// Cópia para um envio: o `send_heavy` para `server` vai por SSH quando o endereço salvo não abre, antes do Connect.
    pub fn with_ssh(&self, server: &str, login: SshLogin) -> Self {
        Self { ssh: Some(Arc::new(SshRoute { server: server.to_owned(), login, held: Default::default() })), ..self.clone() }
    }

    /// O envio de agora iria por SSH, pelo que se vê sem entrar: a chave pode pedir o toque ou o sim da pessoa.
    pub async fn might_go_by_ssh(&self, server: &str, login: &SshLogin) -> bool {
        let slot = self.slot(server);
        let mut known = slot.lock().await;
        if let Some((at, ssh)) = *known && at.elapsed() < FOUND_FOR { return ssh; }
        let (book, key) = (self.book.clone(), server.to_owned());
        let Some(cfg) = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten() else { return false };
        let ssh = match self.unopened(server, &cfg).await {
            None => false,
            Some(url) => {
                let mut reachable = false;
                for host in login.candidates(server, address_of(&url).as_deref()).await { reachable = reachable || host.reachable().await; }
                reachable
            }
        };
        *known = Some((Instant::now(), ssh));
        ssh
    }

    fn slot(&self, server: &str) -> Slot { self.connections.ssh.lock().unwrap_or_else(|e| e.into_inner()).entry(server.to_owned()).or_default().clone() }

    /// O endereço salvo, quando ele não abre. O do Connect fica de fora: a entrada pode ter só a credencial de aparelho, que não prova nada por SSH.
    async fn unopened(&self, server: &str, cfg: &PeerCfg) -> Option<reqwest::Url> {
        let url = reqwest::Url::parse(&cfg.base_url).ok().filter(|url| !by_connect(url))?;
        let (host, port) = (url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_owned(), url.port_or_known_default()?);
        let open = matches!(timeout(CONNECT_TIMEOUT, TcpStream::connect((host.as_str(), port))).await, Ok(Ok(_)));
        // O pedido comum que vier depois não paga o mesmo prazo.
        let mut down = self.connections.saved_down.lock().unwrap_or_else(|e| e.into_inner());
        if open { down.remove(server); None } else { down.insert(server.to_owned(), Instant::now()); Some(url) }
    }

    /// `again`: a conexão deste envio caiu, e o exame guardado não vale.
    async fn wire(&self, server: &str, login: &SshLogin, cfg: &PeerCfg, again: bool) -> Option<Wire> {
        let slot = self.slot(server);
        let mut known = slot.lock().await;
        if !again && matches!(*known, Some((at, false)) if at.elapsed() < FOUND_FOR) { return None; }
        let wire = match self.unopened(server, cfg).await {
            Some(url) => timeout(SEARCH, first_open(server, login, cfg, &url)).await.ok().flatten(),
            None => None,
        };
        *known = Some((Instant::now(), wire.is_some()));
        wire
    }
}

async fn first_open(server: &str, login: &SshLogin, cfg: &PeerCfg, url: &reqwest::Url) -> Option<Wire> {
    for host in login.candidates(server, address_of(url).as_deref()).await {
        for target in targets(url) {
            match Wire::open(login, &host.name, &target, server, &cfg.token).await {
                Ok(wire) => {
                    tracing::info!(code = "peer.ssh_route", peer = server, "o envio para '{server}' vai por SSH");
                    return Some(wire);
                }
                Err(error) => {
                    tracing::warn!(code = "peer.ssh_unavailable", peer = server, "SSH para '{server}' não serviu: {error}");
                    // Entrou, mas nada escuta neste endereço de lá: o outro ainda pode servir. Sem entrar, não.
                    if !error.contains("forwarding failed") { break; }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn url(text: &str) -> reqwest::Url { reqwest::Url::parse(text).unwrap() }

    #[test]
    fn a_name_is_read_as_ssh_resolves_it() {
        let host = Host::read("casa", "user eu\nhostname 192.168.0.7\nport 2222\nproxyjump none\nuserknownhostsfile /h/a /h/b\n").unwrap();
        assert_eq!((host.address.as_str(), host.port, host.proxied, host.known_as.as_str()), ("192.168.0.7", 2222, false, "[192.168.0.7]:2222"));
        assert_eq!(host.known_files, ["/h/a", "/h/b"]);
        let host = Host::read("casa", "hostname casa\nport 22\nhostkeyalias nota\nproxycommand nc %h %p\n").unwrap();
        assert_eq!((host.proxied, host.known_as.as_str()), (true, "nota"));
        assert_eq!(Host::read("casa", "erro"), None);
    }

    #[test]
    fn the_name_of_the_machine_comes_first_and_another_machine_is_left_out() {
        let rank = |name: &str, to: &str, address: Option<&str>| Host::read(name, &format!("hostname {to}\n")).unwrap().rank("note", address);
        let ip = Some("192.168.0.7");
        assert_eq!((rank("Note", "10.0.0.2", ip), rank("casa", "192.168.0.7", ip), rank("192.168.0.7", "192.168.0.7", ip), rank("trabalho", "10.0.0.9", ip)), (Some(0), Some(1), Some(2), None));
        assert_eq!(rank("lab", "lab", Some("lab.tail1.ts.net")), Some(0));
        assert_eq!(rank("trabalho", "10.0.0.9", None), None);
    }

    #[test]
    fn the_connect_and_this_machine_are_not_ssh_addresses() {
        assert_eq!(address_of(&url("http://192.168.0.7:8765")).as_deref(), Some("192.168.0.7"));
        for bad in ["https://note.acme.hangar.dev.br", "http://127.0.0.1:8765", "http://localhost:8765"] { assert_eq!(address_of(&url(bad)), None, "{bad}"); }
        assert_eq!(targets(&url("http://192.168.0.7:9000")), ["127.0.0.1:9000", "192.168.0.7:9000"]);
        assert_eq!(targets(&url("https://note.tail1.ts.net")), ["127.0.0.1:8765"]);
    }

    /// Nada é perguntado, máquina que o SSH não conhece é recusada e nenhuma opção vem do nome.
    #[test]
    fn ssh_never_asks_nor_trusts_a_new_machine() {
        let args = arguments("casa", "127.0.0.1:8765");
        for option in ["BatchMode=yes", "StrictHostKeyChecking=yes", "ForwardAgent=no"] { assert!(args.iter().any(|arg| arg == option), "{option} em {args:?}"); }
        assert_eq!(args[args.len() - 4..], ["-W", "127.0.0.1:8765", "--", "casa"]);
        assert!(!plain("-oProxyCommand=x") && !plain("a b") && plain("note-1.casa_2"));
    }

    /// A senha só aparece depois da prova, na mesma conexão.
    #[tokio::test]
    async fn only_the_same_machine_with_the_same_password_gets_the_package() {
        let bearer = |headers: &axum::http::HeaderMap| headers.get("authorization").map(|value| value.to_str().unwrap().to_owned());
        let app = axum::Router::new().route("/api/peers/prova", axum::routing::get(move |request: axum::extract::Request| async move {
            assert_eq!(bearer(request.headers()), None);
            let challenge = request.uri().query().unwrap().trim_start_matches("desafio=").to_owned();
            json!({"identificador": "lab", "prova": crate::proof("dono", &challenge, "lab", None)}).to_string()
        })).route("/x", axum::routing::put(move |headers: axum::http::HeaderMap, body: String| async move { format!("{} {body}", bearer(&headers).unwrap()) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let wire = || async { Wire::over(TcpStream::connect(address).await.unwrap(), "127.0.0.1:8765", None).await.unwrap() };
        assert_eq!(wire().await.proves("outra", "dono").await, Ok(false));
        assert_eq!(wire().await.proves("lab", "outra-senha").await, Ok(false));
        let mut wire = wire().await;
        assert_eq!(wire.proves("lab", "dono").await, Ok(true));
        let (status, raw) = wire.request(reqwest::Method::PUT, "/x", Some("dono"), Some((Bytes::from_static(b"parte"), "application/octet-stream")), 1024).await.unwrap();
        assert_eq!((status.as_u16(), String::from_utf8(raw).unwrap().as_str()), (200, "Bearer dono parte"));
    }
}
