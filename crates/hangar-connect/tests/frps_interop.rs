//! Prova do túnel contra o `frps` de verdade, na `FRP_VERSION`: o binário oficial em `HANGAR_FRPS_BIN`, um TLS de teste
//! na frente encaminhando o WebSocket em claro, como o proxy reverso da VPS, e o plugin HTTP do
//! `frps` atendido pelo próprio teste.
#![cfg(feature = "frps-interop")]

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::header;
use axum::routing::post;
use axum::Router;
use hangar_connect::tunnel::transport::Endpoint;
use hangar_connect::tunnel::work::LocalDialer;
use hangar_connect::tunnel::{Site, Tunnel, TunnelConfig, TunnelHandle, TunnelState};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_rustls::{TlsAcceptor, TlsConnector};

const TOKEN: &str = "token-do-frps-de-teste";
const MACHINE_KEY: &str = "chave-da-maquina-de-teste";
const HOST: &str = "pc.conta.hangar.dev.br";
const BODY: &str = "ola pelo tunel";
/// Teto: bem acima de login, backoff e subida do `frps`; só estoura se travar.
const CEILING: Duration = Duration::from_secs(60);
/// Assinatura do PROXY v2 (seção 2.2 da especificação do HAProxy).
const PROXY_V2_SIGNATURE: [u8; 12] = *b"\r\n\r\n\0\r\nQUIT\n";

fn frps_bin() -> PathBuf {
    match std::env::var_os("HANGAR_FRPS_BIN") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => panic!(
            "HANGAR_FRPS_BIN não definido: aponte para o frps 0.71.0 do release oficial do frp \
             (o mesmo pacote que binaries.rs confere)"
        ),
    }
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Raiz de teste e um certificado de servidor para cada nome.
struct Pki {
    root: CertificateDer<'static>,
    leaves: HashMap<String, (CertificateDer<'static>, PrivateKeyDer<'static>)>,
}

impl Pki {
    fn new(names: &[&str]) -> Self {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::DigitalSignature];
        let ca = rcgen::CertifiedIssuer::self_signed(ca_params, ca_key).unwrap();
        let leaves = names
            .iter()
            .map(|name| {
                let key = rcgen::KeyPair::generate().unwrap();
                let mut params = rcgen::CertificateParams::new(vec![(*name).to_owned()]).unwrap();
                params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
                let cert = params.signed_by(&key, &*ca).unwrap();
                let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
                ((*name).to_owned(), (cert.der().clone(), key))
            })
            .collect();
        Self { root: ca.der().clone(), leaves }
    }

    fn acceptor(&self, name: &str) -> TlsAcceptor {
        let (cert, key) = self.leaves.get(name).expect("nome sem certificado");
        let config = rustls::ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], key.clone_key())
            .unwrap();
        TlsAcceptor::from(Arc::new(config))
    }

    fn connector(&self) -> TlsConnector {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.root.clone()).unwrap();
        let config = rustls::ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        TlsConnector::from(Arc::new(config))
    }
}

/// Porta fixa do `frps`, presa a este caso enquanto ele vive.
///
/// O `frps` só aceita porta fixa e a abre depois que o teste a solta (e de novo no reinício). Na
/// faixa efêmera, nesse intervalo um `connect` ou `bind(0)` de outro caso tomava a porta e o
/// `frps` saía com "address already in use"; abaixo dela só quem pede a porta pelo número a
/// pega, e a trava em arquivo segura a porta contra os outros casos e processos desta suíte.
struct PortLease {
    port: u16,
    _lock: std::fs::File,
}

/// Faixa abaixo das portas efêmeras do sistema.
fn fixed_port_range() -> std::ops::Range<u16> {
    let ephemeral_low = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .ok()
        .and_then(|range| range.split_whitespace().next()?.parse::<u16>().ok())
        .unwrap_or(32768);
    let end = ephemeral_low.min(32768);
    let start = end.saturating_sub(10_000).max(1024);
    assert!(end > start + 100, "sem portas abaixo da faixa efêmera ({ephemeral_low}) para o frps");
    start..end
}

/// Uma pasta por usuário: no `/tmp` compartilhado a de outro usuário não deixa criar as travas.
fn lock_dir() -> PathBuf {
    #[cfg(unix)]
    // SAFETY: `geteuid()` não falha nem tem efeito colateral.
    let name = format!("hangar-frps-interop-ports-{}", unsafe { libc::geteuid() });
    #[cfg(not(unix))]
    let name = "hangar-frps-interop-ports".to_owned();
    std::env::temp_dir().join(name)
}

fn lease_port() -> PortLease {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let range = fixed_port_range();
    let size = u32::from(range.end - range.start);
    let dir = lock_dir();
    std::fs::create_dir_all(&dir).unwrap();
    // Começo diferente por processo: suítes paralelas não disputam as mesmas portas.
    let offset = std::process::id().wrapping_mul(7919);
    for _ in 0..size {
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let port = range.start + u16::try_from(offset.wrapping_add(next) % size).unwrap();
        let lock = std::fs::File::create(dir.join(format!("{port}.lock"))).unwrap();
        if lock.try_lock().is_err() {
            continue;
        }
        // Porta presa por outro programa fica de fora.
        if std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return PortLease { port, _lock: lock };
        }
    }
    panic!("nenhuma porta livre em {range:?} para o frps");
}

/// Chamada que o `frps` fez ao plugin.
#[derive(Debug)]
struct PluginCall {
    op: String,
    content: Value,
}

struct PluginState {
    /// Motivo da recusa do Login; `None` aceita sem mudar nada.
    reject_login: Option<String>,
    calls: mpsc::UnboundedSender<PluginCall>,
}

/// Formato de `pkg/plugin/server/http.go` e `types.go`: POST com `?op=` e `{version, op, content}`.
async fn plugin_handler(
    State(state): State<Arc<PluginState>>,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> ([(header::HeaderName, &'static str); 1], String) {
    let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let op = query.get("op").cloned().unwrap_or_default();
    let reply = match (op.as_str(), &state.reject_login) {
        ("Login", Some(reason)) => json!({"reject": true, "reject_reason": reason}),
        _ => json!({"reject": false, "unchange": true}),
    };
    let _ = state.calls.send(PluginCall { op, content: request["content"].clone() });
    ([(header::CONTENT_TYPE, "application/json")], reply.to_string())
}

async fn start_plugin(reject_login: Option<String>) -> (u16, mpsc::UnboundedReceiver<PluginCall>, JoinHandle<()>) {
    let (calls, calls_rx) = mpsc::unbounded_channel();
    let state = Arc::new(PluginState { reject_login, calls });
    let app = Router::new().route("/handler", post(plugin_handler)).with_state(state);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (port, calls_rx, task)
}

/// Portas e arquivo de um `frps`; reiniciar reaproveita os mesmos.
struct FrpsConfig {
    path: PathBuf,
    bind: SocketAddr,
    vhost_https: u16,
    _ports: [PortLease; 2],
}

fn write_frps_config(dir: &Path, plugin_port: u16) -> FrpsConfig {
    let ports = [lease_port(), lease_port()];
    let (bind_port, vhost_https) = (ports[0].port, ports[1].port);
    // Sem TLS próprio: quem termina o TLS é a frente, e o WebSocket chega em claro.
    let config = json!({
        "bindAddr": "127.0.0.1",
        "bindPort": bind_port,
        "vhostHTTPSPort": vhost_https,
        "auth": {"method": "token", "token": TOKEN},
        "log": {"to": "console", "level": "debug", "disablePrintColor": true},
        "httpPlugins": [{
            "name": "hangar",
            "addr": format!("127.0.0.1:{plugin_port}"),
            "path": "/handler",
            "ops": ["Login", "NewProxy"],
        }],
    });
    let path = dir.join("frps.json");
    std::fs::write(&path, config.to_string()).unwrap();
    FrpsConfig { path, bind: SocketAddr::from((Ipv4Addr::LOCALHOST, bind_port)), vhost_https, _ports: ports }
}

/// O `frps` rodando, com o log inteiro guardado para o diagnóstico das falhas.
struct Frps {
    child: Child,
    log: watch::Receiver<Vec<String>>,
}

impl Frps {
    async fn start(config: &FrpsConfig) -> Self {
        let mut child = Command::new(frps_bin())
            .arg("-c")
            .arg(&config.path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("o frps de HANGAR_FRPS_BIN não abriu");
        let (tx, log) = watch::channel(Vec::new());
        let tx = Arc::new(tx);
        spawn_log_reader(child.stdout.take().unwrap(), tx.clone());
        spawn_log_reader(child.stderr.take().unwrap(), tx);
        let frps = Self { child, log };
        frps.wait_log("frps started successfully").await;
        frps
    }

    fn log_text(&self) -> String {
        self.log.borrow().join("\n")
    }

    /// Espera a linha aparecer; o processo que sai antes fecha o canal e a espera falha com o log.
    async fn wait_log(&self, needle: &str) {
        let mut log = self.log.clone();
        let found = timeout(CEILING, log.wait_for(|lines| lines.iter().any(|line| line.contains(needle)))).await;
        if !matches!(found, Ok(Ok(_))) {
            panic!("o frps não escreveu {needle:?}; log:\n{}", self.log_text());
        }
    }

    async fn kill(&mut self) {
        self.child.kill().await.unwrap();
    }
}

fn spawn_log_reader(out: impl AsyncRead + Unpin + Send + 'static, log: Arc<watch::Sender<Vec<String>>>) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(out).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            log.send_modify(|lines| lines.push(line));
        }
    });
}

/// Frente TLS com o certificado de "localhost": termina o TLS e emenda os bytes ao `frps`.
async fn start_front(pki: &Pki, frps: SocketAddr) -> (u16, JoinHandle<()>) {
    let acceptor = pki.acceptor("localhost");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                let Ok(mut backend) = TcpStream::connect(frps).await else { return };
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut backend).await;
            });
        }
    });
    (port, task)
}

/// O que o servidor local viu de um visitante.
#[derive(Debug)]
struct Visit {
    src: SocketAddr,
    dst: SocketAddr,
    request_line: String,
}

/// Servidor do site: lê o PROXY v2, termina o TLS com o certificado do host e responde.
async fn start_site(pki: &Pki) -> (SocketAddr, mpsc::UnboundedReceiver<Result<Visit, String>>, JoinHandle<()>) {
    let acceptor = pki.acceptor(HOST);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (visits, visits_rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, visits) = (acceptor.clone(), visits.clone());
            tokio::spawn(async move {
                let _ = visits.send(serve_visit(tcp, acceptor).await);
            });
        }
    });
    (addr, visits_rx, task)
}

async fn serve_visit(mut tcp: TcpStream, acceptor: TlsAcceptor) -> Result<Visit, String> {
    let mut fixed = [0u8; 16];
    tcp.read_exact(&mut fixed).await.map_err(|e| format!("sem cabeçalho PROXY: {e}"))?;
    if fixed[..12] != PROXY_V2_SIGNATURE || fixed[12] != 0x21 {
        return Err(format!("cabeçalho PROXY v2 inválido: {fixed:02x?}"));
    }
    let mut addresses = vec![0u8; usize::from(u16::from_be_bytes([fixed[14], fixed[15]]))];
    tcp.read_exact(&mut addresses).await.map_err(|e| format!("endereços do PROXY incompletos: {e}"))?;
    let (src, dst) = match (fixed[13], addresses.len()) {
        (0x11, 12) => {
            let ip = |at: usize| IpAddr::from(Ipv4Addr::new(addresses[at], addresses[at + 1], addresses[at + 2], addresses[at + 3]));
            let port = |at: usize| u16::from_be_bytes([addresses[at], addresses[at + 1]]);
            (SocketAddr::new(ip(0), port(8)), SocketAddr::new(ip(4), port(10)))
        }
        (0x21, 36) => {
            let ip = |at: usize| IpAddr::from(Ipv6Addr::from(<[u8; 16]>::try_from(&addresses[at..at + 16]).unwrap()));
            let port = |at: usize| u16::from_be_bytes([addresses[at], addresses[at + 1]]);
            (SocketAddr::new(ip(0), port(32)), SocketAddr::new(ip(16), port(34)))
        }
        (family, len) => return Err(format!("família {family:#04x} com {len} bytes de endereço")),
    };
    let mut tls = acceptor.accept(tcp).await.map_err(|e| format!("TLS do site falhou: {e}"))?;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let byte = tls.read_u8().await.map_err(|e| format!("pedido HTTP incompleto: {e}"))?;
        head.push(byte);
    }
    let request_line = String::from_utf8_lossy(&head).lines().next().unwrap_or_default().to_owned();
    let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}", BODY.len());
    tls.write_all(response.as_bytes()).await.map_err(|e| e.to_string())?;
    tls.shutdown().await.map_err(|e| e.to_string())?;
    Ok(Visit { src, dst, request_line })
}

/// Visitante: HTTPS pela porta de vhost do `frps` com SNI do host. Devolve o endereço local usado e a
/// resposta inteira.
async fn visit(pki: &Pki, vhost_https: u16) -> (SocketAddr, String) {
    let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, vhost_https)).await.unwrap();
    let me = tcp.local_addr().unwrap();
    let name = ServerName::try_from(HOST.to_owned()).unwrap();
    let mut tls = timeout(CEILING, pki.connector().connect(name, tcp))
        .await
        .expect("o TLS do visitante não terminou")
        .expect("o TLS do visitante não chegou ao site pelo túnel");
    let request = format!("GET /ola HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n");
    tls.write_all(request.as_bytes()).await.unwrap();
    tls.flush().await.unwrap();
    let mut response = Vec::new();
    timeout(CEILING, tls.read_to_end(&mut response)).await.expect("a resposta não terminou").unwrap();
    (me, String::from_utf8(response).unwrap())
}

/// Tudo de um caso: plugin, `frps`, frente TLS, site local e o túnel apontando para eles.
struct Rig {
    _dir: tempfile::TempDir,
    pki: Pki,
    plugin: mpsc::UnboundedReceiver<PluginCall>,
    config: FrpsConfig,
    frps: Frps,
    visits: mpsc::UnboundedReceiver<Result<Visit, String>>,
    tunnel: Option<TunnelHandle>,
    tasks: Vec<JoinHandle<()>>,
}

impl Rig {
    async fn start(name: &str, reject_login: Option<String>) -> Self {
        let dir = tempfile::Builder::new().prefix(&format!("hangar-frps-interop-{name}-")).tempdir().unwrap();
        let pki = Pki::new(&["localhost", HOST]);
        let (plugin_port, plugin, plugin_task) = start_plugin(reject_login).await;
        let config = write_frps_config(dir.path(), plugin_port);
        let frps = Frps::start(&config).await;
        let (front_port, front_task) = start_front(&pki, config.bind).await;
        let (site, visits, site_task) = start_site(&pki).await;
        let endpoint = Endpoint {
            server_addr: "localhost".to_owned(),
            port: front_port,
            extra_root: Some(pki.root.clone()),
            proxy: None,
            ignored_proxy: None,
        };
        let sites = vec![Site { host: HOST.to_owned() }];
        let config_tunnel = TunnelConfig::new(endpoint, TOKEN.to_owned(), MACHINE_KEY.to_owned(), sites);
        let tunnel = Tunnel::start_with_local(config_tunnel, LocalDialer::tcp(site));
        Self {
            _dir: dir,
            pki,
            plugin,
            config,
            frps,
            visits,
            tunnel: Some(tunnel),
            tasks: vec![plugin_task, front_task, site_task],
        }
    }

    fn tunnel(&self) -> &TunnelHandle {
        self.tunnel.as_ref().unwrap()
    }

    async fn wait_state(&self, what: &str, want: impl Fn(&TunnelState) -> bool) -> TunnelState {
        let mut events = self.tunnel().events();
        let reached = match timeout(CEILING, events.wait_for(|state| want(state))).await {
            Ok(Ok(state)) => Some(state.clone()),
            _ => None,
        };
        reached.unwrap_or_else(|| {
            panic!(
                "o túnel não chegou a {what}; último estado {:?}; log do frps:\n{}",
                *events.borrow(),
                self.frps.log_text()
            )
        })
    }

    async fn plugin_call(&mut self, op: &str) -> Value {
        loop {
            let call = timeout(CEILING, self.plugin.recv()).await.expect("o plugin não recebeu a chamada").unwrap();
            if call.op == op {
                return call.content;
            }
        }
    }

    /// O `frps` só escreve esta linha depois de pôr o host no vhost.
    async fn wait_proxy_up(&self) {
        self.frps.wait_log(&format!("new proxy [{HOST}] type [https] success")).await;
    }

    /// Uma requisição HTTPS pelo túnel; confere a resposta e o PROXY v2 com o endereço do visitante.
    async fn visit_through_tunnel(&mut self) {
        let (me, response) = visit(&self.pki, self.config.vhost_https).await;
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "resposta: {response:?}");
        assert!(response.ends_with(BODY), "resposta: {response:?}");
        let seen = timeout(CEILING, self.visits.recv()).await.expect("o site não registrou a visita").unwrap();
        let seen = seen.unwrap_or_else(|e| panic!("o site recebeu errado: {e}"));
        assert_eq!(seen.src, me, "o PROXY v2 tem de trazer o IP e a porta de quem chamou");
        assert_eq!(seen.dst.port(), self.config.vhost_https);
        assert_eq!(seen.request_line, "GET /ola HTTP/1.1");
    }

    async fn stop(mut self) {
        let tunnel = self.tunnel.take().unwrap();
        timeout(CEILING, tunnel.stop()).await.expect("o túnel não parou");
        self.frps.kill().await;
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_frps_has_the_pinned_version() {
    let out = Command::new(frps_bin()).arg("--version").output().await.expect("o frps não abriu");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0.71.0");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn login_https_proxy_and_visitor_with_proxy_v2() {
    let mut rig = Rig::start("login", None).await;
    rig.wait_state("LoggedIn", |state| matches!(state, TunnelState::LoggedIn { .. })).await;

    // O plugin da VPS acha a máquina por metas.key e confere o domínio do proxy.
    let login = rig.plugin_call("Login").await;
    assert_eq!(login["metas"]["key"], MACHINE_KEY);
    assert_eq!(login["version"], "0.71.0");
    let proxy = rig.plugin_call("NewProxy").await;
    assert_eq!(proxy["proxy_name"], HOST);
    assert_eq!(proxy["proxy_type"], "https");
    assert_eq!(proxy["custom_domains"], json!([HOST]));

    rig.wait_proxy_up().await;
    rig.visit_through_tunnel().await;
    assert!(matches!(*rig.tunnel().events().borrow(), TunnelState::LoggedIn { .. }));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_refuses_login_with_its_reason() {
    let reason = "maquina removida da conta";
    let rig = Rig::start("recusa", Some(reason.to_owned())).await;
    let state = rig.wait_state("LoginRefused", |state| matches!(state, TunnelState::LoginRefused { .. })).await;
    assert_eq!(state, TunnelState::LoginRefused { reason: reason.to_owned() });
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restarted_frps_client_returns_and_proxy_reappears() {
    let mut rig = Rig::start("reinicio", None).await;
    rig.wait_state("LoggedIn", |state| matches!(state, TunnelState::LoggedIn { .. })).await;
    rig.wait_proxy_up().await;
    rig.visit_through_tunnel().await;

    rig.frps.kill().await;
    rig.wait_state("Down depois do frps cair", |state| matches!(state, TunnelState::Down { .. })).await;
    rig.frps = Frps::start(&rig.config).await;

    rig.wait_state("LoggedIn de novo", |state| matches!(state, TunnelState::LoggedIn { .. })).await;
    rig.wait_proxy_up().await;
    rig.visit_through_tunnel().await;
    let log = rig.frps.log_text();
    assert!(!log.contains("already exists"), "o frps novo recusou o proxy repetido:\n{log}");
    assert!(matches!(*rig.tunnel().events().borrow(), TunnelState::LoggedIn { .. }));
    rig.stop().await;
}
