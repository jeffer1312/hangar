//! Envio pesado por dentro do SSH que a pessoa já usa com a outra máquina, quando o endereço salvo não abre. O túnel só vale
//! depois que o Hangar do outro lado prova que é ele, e nada é perguntado: sem chave aceita ou máquina conhecida, não há túnel.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

use super::{CONNECT_TIMEOUT, PeerCfg, PeerClient};

/// O `ssh` deste servidor, com o ambiente e os `Host` do `~/.ssh/config`.
#[derive(Clone, Debug)]
pub struct SshLogin { pub program: PathBuf, pub env: Vec<(String, String)>, pub hosts: Vec<String> }

/// Vive enquanto o envio dura: solto, o `ssh` termina.
pub struct Tunnel { base: String, _child: Child }

impl Tunnel {
    pub fn base(&self) -> &str { &self.base }
}

/// O que a última conferência achou; `Ssh` leva o nome que o `ssh` abriu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Found { Direct, Ssh(String), Nothing }

pub(super) type Slot = Arc<tokio::sync::Mutex<Option<(Instant, Found)>>>;

/// As prévias de um grupo saem juntas e se repetem: uma conferência serve a todas.
const FOUND_FOR: Duration = Duration::from_secs(60);
/// Do `ssh` lançado à porta aberta aqui.
const OPENS_IN: Duration = Duration::from_secs(8);
const SEARCH: Duration = Duration::from_secs(20);
const HOSTS: usize = 3;
/// Porta do Hangar na outra máquina quando o endereço salvo passa por um proxy (Tailscale, Connect).
const HANGAR_PORT: u16 = 8765;

const OPTIONS: [&str; 11] = ["BatchMode=yes", "StrictHostKeyChecking=yes", "ConnectTimeout=5", "ServerAliveInterval=15", "ServerAliveCountMax=3",
    "ControlMaster=no", "ControlPath=none", "ForwardAgent=no", "ForwardX11=no", "PermitLocalCommand=no", "LogLevel=ERROR"];

/// Nunca começa com `-`: o valor vai ao argv do `ssh`.
fn plain(host: &str) -> bool {
    host.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') && host.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn loopback(host: &str) -> bool { host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) }

/// Os nomes a tentar: o `Host` com o nome da máquina, o que aponta para o endereço dela (`resolved`) e o próprio endereço.
fn names(server: &str, address: Option<&str>, resolved: &[(String, String)]) -> Vec<String> {
    let short = address.filter(|host| host.parse::<std::net::IpAddr>().is_err()).and_then(|host| host.split('.').next());
    let named = resolved.iter().filter(|(host, _)| [Some(server), address, short].into_iter().flatten().any(|name| host.eq_ignore_ascii_case(name)));
    let pointed = resolved.iter().filter(|(_, to)| address.is_some_and(|address| to.eq_ignore_ascii_case(address)));
    let mut out: Vec<String> = Vec::new();
    for host in named.chain(pointed).map(|(host, _)| host.as_str()).chain(address) {
        if plain(host) && !out.iter().any(|known| known == host) { out.push(host.to_owned()); }
    }
    out.truncate(HOSTS);
    out
}

/// O endereço salvo como o `ssh` o usaria: sem o do Connect, que não é a máquina, e sem o desta.
fn address_of(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    (!loopback(host) && crate::classify(url.as_str()) != Some(hangar_telemetry::events::PeerKind::Connect)).then(|| host.to_owned())
}

/// Onde o Hangar escuta, visto de dentro da outra máquina: o loopback ou só o endereço da rede.
fn targets(url: &reqwest::Url) -> Vec<(String, u16)> {
    if url.scheme() != "http" { return vec![("127.0.0.1".into(), HANGAR_PORT)]; }
    let port = url.port_or_known_default().unwrap_or(HANGAR_PORT);
    let mut out = vec![("127.0.0.1".to_owned(), port)];
    out.extend(address_of(url).filter(|host| plain(host)).map(|host| (host, port)));
    out
}

fn arguments(host: &str, forwards: &[(u16, &(String, u16))]) -> Vec<String> {
    let mut args: Vec<String> = vec!["-N".into(), "-T".into()];
    for option in OPTIONS { args.extend(["-o".into(), option.into()]); }
    for (local, (target, port)) in forwards { args.extend(["-L".into(), format!("127.0.0.1:{local}:{target}:{port}")]); }
    args.extend(["--".into(), host.into()]);
    args
}

fn free_port() -> std::io::Result<u16> { Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port()) }

/// O Hangar em `base` é `server` e tem a mesma senha, sem que ela saia daqui.
async fn proves(base: &str, server: &str, token: &str) -> bool {
    let challenge = hangar_core::ids::random_hex(32);
    let Ok(http) = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).connect_timeout(CONNECT_TIMEOUT).timeout(OPENS_IN).build() else { return false };
    let Ok(mut resp) = http.get(format!("{base}/api/peers/prova?desafio={challenge}")).send().await else { return false };
    if !resp.status().is_success() { return false; }
    let mut raw = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        raw.extend_from_slice(&chunk);
        if raw.len() > 16 * 1024 { return false; }
    }
    let Ok(answer) = serde_json::from_slice::<serde_json::Value>(&raw) else { return false };
    answer["identificador"] == server && answer["prova"].as_str() == Some(signed(token, &challenge, server).as_str())
}

fn signed(token: &str, challenge: &str, server: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, token.as_bytes());
    ring::hmac::sign(&key, format!("{challenge}|{server}").as_bytes()).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

impl SshLogin {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.env_clear().envs(self.env.iter().map(|(key, value)| (key, value))).stdin(Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
    }

    /// Cada `Host` com o endereço para onde ele aponta, pelo próprio `ssh -G`.
    async fn resolved(&self) -> Vec<(String, String)> {
        let each = self.hosts.iter().filter(|host| plain(host)).take(40).map(|host| async move {
            let out = tokio::time::timeout(CONNECT_TIMEOUT, self.command().args(["-G", "--", host]).output()).await.ok()?.ok()?;
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let to = text.lines().find_map(|line| line.strip_prefix("hostname "))?.trim().to_owned();
            Some((host.clone(), to))
        });
        let mut found = Vec::new();
        for one in each { found.extend(one.await); }
        found
    }

    async fn open(&self, host: &str, server: &str, token: &str, targets: &[(String, u16)]) -> Result<Tunnel, String> {
        let mut forwards = Vec::new();
        for target in targets { forwards.push((free_port().map_err(|error| error.to_string())?, target)); }
        let mut command = self.command();
        command.args(arguments(host, &forwards)).stdout(Stdio::null()).stderr(Stdio::piped());
        hangar_core::terminal_process::die_with_parent(&mut command);
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        let said = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let said = said.clone();
            // Lido até o fim: com o cano cheio o `ssh` pararia.
            tokio::spawn(async move {
                let mut chunk = [0; 1024];
                while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
                    let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
                    if said.len() < 1024 { said.push_str(&String::from_utf8_lossy(&chunk[..read])); }
                }
            });
        }
        let started = Instant::now();
        while tokio::net::TcpStream::connect(("127.0.0.1", forwards[0].0)).await.is_err() {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("{status}: {}", said.lock().unwrap_or_else(|e| e.into_inner()).trim()));
            }
            if started.elapsed() > OPENS_IN { return Err("sem resposta no prazo".into()); }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        for (local, _) in &forwards {
            let base = format!("http://127.0.0.1:{local}");
            if proves(&base, server, token).await { return Ok(Tunnel { base, _child: child }); }
        }
        Err("o Hangar desta máquina não respondeu por dentro do SSH".into())
    }
}

impl PeerClient {
    /// Cópia que manda o pacote pesado para `server` por `base` no lugar do endereço salvo. O Connect segue como reserva.
    pub fn through(&self, server: &str, base: &str) -> Self {
        Self { tunnel: Some((server.to_owned(), base.to_owned())), connections: Arc::default(), ..self.clone() }
    }

    /// O túnel para um envio de agora; `None`: o endereço salvo abre, ou não há SSH que chegue lá.
    pub async fn ssh_tunnel(&self, server: &str, login: &SshLogin) -> Option<Tunnel> {
        let slot = self.slot(server);
        let mut found = slot.lock().await;
        let (what, tunnel) = self.search(server, login, found.take().map(|(_, found)| found)).await;
        *found = Some((Instant::now(), what));
        tunnel
    }

    /// O envio de agora iria por SSH.
    pub async fn goes_by_ssh(&self, server: &str, login: &SshLogin) -> bool {
        let slot = self.slot(server);
        let mut found = slot.lock().await;
        if let Some((at, what)) = found.as_ref() && at.elapsed() < FOUND_FOR { return matches!(what, Found::Ssh(_)); }
        let (what, _) = self.search(server, login, found.take().map(|(_, found)| found)).await;
        let ssh = matches!(what, Found::Ssh(_));
        *found = Some((Instant::now(), what));
        ssh
    }

    fn slot(&self, server: &str) -> Slot { self.connections.ssh.lock().unwrap_or_else(|e| e.into_inner()).entry(server.to_owned()).or_default().clone() }

    async fn search(&self, server: &str, login: &SshLogin, last: Option<Found>) -> (Found, Option<Tunnel>) {
        let Ok(cfg) = self.cfg_of(server).await else { return (Found::Nothing, None) };
        let Ok(url) = reqwest::Url::parse(&cfg.base_url) else { return (Found::Nothing, None) };
        if opens(&url).await { return (Found::Direct, None); }
        match tokio::time::timeout(SEARCH, first_open(server, login, &cfg, &url, last)).await {
            Ok(Some((host, tunnel))) => (Found::Ssh(host), Some(tunnel)),
            _ => (Found::Nothing, None),
        }
    }
}

async fn opens(url: &reqwest::Url) -> bool {
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    matches!(tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect((host, port))).await, Ok(Ok(_)))
}

async fn first_open(server: &str, login: &SshLogin, cfg: &PeerCfg, url: &reqwest::Url, last: Option<Found>) -> Option<(String, Tunnel)> {
    let mut hosts = names(server, address_of(url).as_deref(), &login.resolved().await);
    if let Some(Found::Ssh(host)) = last && let Some(at) = hosts.iter().position(|known| *known == host) { hosts.swap(0, at); }
    let targets = targets(url);
    for host in hosts {
        match login.open(&host, server, &cfg.token, &targets).await {
            Ok(tunnel) => {
                tracing::info!(code = "peer.ssh_tunnel", peer = server, "o envio para '{server}' vai por SSH");
                return Some((host, tunnel));
            }
            Err(error) => tracing::info!(code = "peer.ssh_unavailable", peer = server, "SSH para '{server}' não serviu: {error}"),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{PeerBook, Route};
    use serde_json::json;

    fn url(text: &str) -> reqwest::Url { reqwest::Url::parse(text).unwrap() }

    #[test]
    fn the_names_of_the_machine_come_before_its_address() {
        let known = [("trabalho", "10.0.0.9"), ("casa", "192.168.0.7"), ("Note", "note.tail1.ts.net"), ("outra", "10.0.0.1")]
            .map(|(host, to)| (host.to_owned(), to.to_owned()));
        assert_eq!(names("note", Some("192.168.0.7"), &known), ["Note", "casa", "192.168.0.7"]);
        assert_eq!(names("lab", Some("note.tail1.ts.net"), &known), ["Note", "note.tail1.ts.net"]);
        assert_eq!(names("lab", None, &known), [""; 0]);
        assert_eq!(names("lab", Some("-oProxyCommand=x"), &[]), [""; 0], "nada que o ssh leia como opção");
    }

    #[test]
    fn the_connect_and_this_machine_are_not_ssh_addresses() {
        assert_eq!(address_of(&url("http://192.168.0.7:8765")).as_deref(), Some("192.168.0.7"));
        for bad in ["https://note.acme.hangar.dev.br", "http://127.0.0.1:8765", "http://localhost:8765"] { assert_eq!(address_of(&url(bad)), None, "{bad}"); }
        assert_eq!(targets(&url("http://192.168.0.7:9000")), [("127.0.0.1".to_owned(), 9000), ("192.168.0.7".to_owned(), 9000)]);
        assert_eq!(targets(&url("https://note.tail1.ts.net")), [("127.0.0.1".to_owned(), HANGAR_PORT)]);
    }

    /// Nada é perguntado, máquina que o SSH não conhece é recusada e a porta só abre nesta máquina.
    #[test]
    fn ssh_never_asks_nor_trusts_a_new_machine() {
        let args = arguments("casa", &[(4000, &("127.0.0.1".to_owned(), 8765))]);
        for option in ["BatchMode=yes", "StrictHostKeyChecking=yes", "ForwardAgent=no", "127.0.0.1:4000:127.0.0.1:8765"] { assert!(args.iter().any(|arg| arg == option), "{option} em {args:?}"); }
        assert_eq!(args[args.len() - 2..], ["--", "casa"]);
    }

    async fn hangar(id: &'static str, token: &'static str) -> String {
        let app = axum::Router::new().route("/api/peers/prova", axum::routing::get(move |request: axum::extract::Request| async move {
            assert!(!request.headers().contains_key("authorization"), "a senha não vai antes da prova");
            let challenge = request.uri().query().unwrap().trim_start_matches("desafio=").to_owned();
            json!({"identificador": id, "prova": signed(token, &challenge, id)}).to_string()
        })).route("/x", axum::routing::put(|| async { "{}" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        base
    }

    #[tokio::test]
    async fn only_the_same_machine_with_the_same_password_is_accepted() {
        let base = hangar("lab", "dono").await;
        assert!(proves(&base, "lab", "dono").await);
        assert!(!proves(&base, "outra", "dono").await);
        assert!(!proves(&base, "lab", "outra-senha").await);
    }

    #[tokio::test]
    async fn the_heavy_package_goes_through_the_tunnel_and_the_rest_does_not() {
        let base = hangar("lab", "dono").await;
        let closed = format!("http://127.0.0.1:{}", free_port().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, json!({"lab": {"base_url": closed, "token": "dono"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file)));
        let through = client.through("lab", &base);
        let send = |client: PeerClient| async move { client.send_heavy("lab", reqwest::Method::PUT, "/x", Some((vec![1], "application/octet-stream")), 1024).await.is_ok() };
        assert!(send(through.clone()).await);
        assert!(!send(client).await);
        assert_eq!(through.route("lab"), None::<Route>, "o caminho comum não aprende com o túnel");
    }
}
