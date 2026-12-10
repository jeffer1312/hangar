//! Transporte até o `frps`: TCP (direto ou pelo proxy HTTP do ambiente), TLS verificado, WebSocket
//! em `/~!frp` e yamux por cima, como o `frpc` 0.71.0 com `protocol = "wss"`.

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use base64::Engine;
use bytes::{Buf, Bytes};
use futures_util::{Sink, StreamExt};
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{header, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::WebSocketStream;

pub use tokio_yamux::StreamHandle as MuxStream;

pub const DEFAULT_PORT: u16 = 443;
const WS_PATH: &str = "/~!frp";
/// Teto para TCP, proxy, TLS e WebSocket juntos; o `frpc` dá 10 s só ao TCP.
const DIAL_TIMEOUT: Duration = Duration::from_secs(15);
/// A janela que o `frpc` anuncia por stream (`MaxStreamWindowSize`).
const MAX_STREAM_WINDOW: u32 = 6 * 1024 * 1024;
const MAX_PROXY_HEAD: usize = 8192;
/// Mesma ordem de busca dos clientes HTTP; o `frpc` só lia `http_proxy`.
const PROXY_VARS: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];

/// Onde fica o `frps` e como chegar nele.
#[derive(Clone)]
pub struct Endpoint {
    /// Nome do servidor: vai no SNI, no `Host` e no `Origin`.
    pub server_addr: String,
    pub port: u16,
    /// Raiz aceita além das do sistema; só os testes, com certificado do `rcgen`.
    pub extra_root: Option<CertificateDer<'static>>,
    pub proxy: Option<HttpProxy>,
}

/// Proxy HTTP que abre o caminho por `CONNECT`.
#[derive(Clone, PartialEq)]
pub struct HttpProxy {
    pub host: String,
    pub port: u16,
    /// Usuário e senha da URL, já decodificados.
    pub auth: Option<(String, String)>,
}

// Sem a senha: o proxy aparece em log e em erro.
impl fmt::Debug for HttpProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpProxy")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.auth.as_ref().map(|(user, _)| user))
            .finish()
    }
}

#[derive(Debug)]
pub enum TransportError {
    Proxy(String),
    Tcp(io::Error),
    Tls(io::Error),
    WebSocket(tungstenite::Error),
    Timeout,
    Mux(tokio_yamux::Error),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Proxy(msg) => write!(f, "proxy: {msg}"),
            Self::Tcp(e) => write!(f, "não conectou ao servidor do túnel: {e}"),
            Self::Tls(e) => write!(f, "TLS com o servidor do túnel falhou: {e}"),
            Self::WebSocket(e) => write!(f, "o servidor do túnel recusou o WebSocket: {e}"),
            Self::Timeout => f.write_str("o servidor do túnel não respondeu a tempo"),
            Self::Mux(e) => write!(f, "sessão do túnel indisponível: {e}"),
        }
    }
}

impl std::error::Error for TransportError {}

/// Primeiro proxy definido no ambiente; valor que não é `http://` vira erro, não conexão direta.
pub fn proxy_from_env(get: impl Fn(&str) -> Option<String>) -> Result<Option<HttpProxy>, TransportError> {
    for var in PROXY_VARS {
        let Some(raw) = get(var) else { continue };
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        // O valor pode ter senha: o erro cita só a variável.
        return HttpProxy::parse(raw)
            .map(Some)
            .ok_or_else(|| TransportError::Proxy(format!("{var} não é um proxy http:// válido")));
    }
    Ok(None)
}

impl HttpProxy {
    fn parse(raw: &str) -> Option<Self> {
        let rest = match raw.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => rest,
            Some(_) => return None,
            None => raw,
        };
        let authority = rest.split('/').next().unwrap_or(rest);
        let (auth, host_port) = match authority.rsplit_once('@') {
            Some((userinfo, host_port)) => {
                let (user, pass) = userinfo.split_once(':').unwrap_or((userinfo, ""));
                (Some((decode(user)?, decode(pass)?)), host_port)
            }
            None => (None, authority),
        };
        let (host, port) = split_host_port(host_port)?;
        Some(Self { host, port, auth })
    }
}

fn decode(part: &str) -> Option<String> {
    percent_encoding::percent_decode_str(part).decode_utf8().ok().map(Into::into)
}

fn split_host_port(host_port: &str) -> Option<(String, u16)> {
    const HTTP_PORT: u16 = 80;
    if let Some(rest) = host_port.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after {
            "" => HTTP_PORT,
            _ => after.strip_prefix(':')?.parse().ok()?,
        };
        return (!host.is_empty()).then(|| (host.to_owned(), port));
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (host_port, HTTP_PORT),
    };
    (!host.is_empty() && !host.contains(':')).then(|| (host.to_owned(), port))
}

/// Pede ao proxy o caminho até `host:port`. Lê a resposta byte a byte para não engolir nada do
/// que vem depois dela.
pub async fn proxy_connect<S>(io: &mut S, proxy: &HttpProxy, host: &str, port: u16) -> Result<(), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let target = format!("{host}:{port}");
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some((user, pass)) = &proxy.auth {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    let fail = |e: io::Error| TransportError::Proxy(format!("conversa com o proxy falhou: {e}"));
    io.write_all(request.as_bytes()).await.map_err(fail)?;
    io.flush().await.map_err(fail)?;

    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MAX_PROXY_HEAD {
            return Err(TransportError::Proxy("resposta do proxy grande demais".into()));
        }
        head.push(io.read_u8().await.map_err(fail)?);
    }
    let head = String::from_utf8_lossy(&head);
    let status_line = head.lines().next().unwrap_or_default();
    let status = status_line.split_whitespace().nth(1).unwrap_or_default();
    if status.len() == 3 && status.starts_with('2') {
        Ok(())
    } else {
        Err(TransportError::Proxy(format!("o proxy recusou o CONNECT: {status_line}")))
    }
}

/// Abre a sessão yamux até o `frps`.
pub async fn connect(endpoint: &Endpoint) -> Result<Mux, TransportError> {
    let ws = tokio::time::timeout(DIAL_TIMEOUT, dial(endpoint)).await.map_err(|_| TransportError::Timeout)??;
    Ok(Mux::client(WsIo::new(ws)))
}

async fn dial(endpoint: &Endpoint) -> Result<WebSocketStream<TlsStream<TcpStream>>, TransportError> {
    let tls = tls_config(endpoint.extra_root.clone())?;
    let name = ServerName::try_from(endpoint.server_addr.clone())
        .map_err(|e| TransportError::Tls(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
    let host = endpoint.server_addr.as_str();
    let tcp = match &endpoint.proxy {
        Some(proxy) => {
            let mut tcp = TcpStream::connect((proxy.host.as_str(), proxy.port)).await.map_err(|e| {
                TransportError::Proxy(format!("não conectou ao proxy {}:{}: {e}", proxy.host, proxy.port))
            })?;
            hangar_core::net::nodelay(&mut tcp);
            proxy_connect(&mut tcp, proxy, host, endpoint.port).await?;
            tcp
        }
        None => {
            let mut tcp = TcpStream::connect((host, endpoint.port)).await.map_err(TransportError::Tcp)?;
            hangar_core::net::nodelay(&mut tcp);
            tcp
        }
    };
    let tls = tokio_rustls::TlsConnector::from(Arc::new(tls)).connect(name, tcp).await.map_err(TransportError::Tls)?;
    ws_handshake(tls, host).await
}

fn tls_config(extra_root: Option<CertificateDer<'static>>) -> Result<rustls::ClientConfig, TransportError> {
    let tls_error = |e: rustls::Error| TransportError::Tls(io::Error::other(e));
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let verifier = match extra_root {
        Some(root) => rustls_platform_verifier::Verifier::new_with_extra_roots([root], provider.clone()),
        None => rustls_platform_verifier::Verifier::new(provider.clone()),
    }
    .map_err(tls_error)?;
    // `alpn_protocols` fica vazio: com `h2` oferecido quem atende na 443 pode escolher HTTP/2, e o
    // WebSocket só sobe por HTTP/1.1.
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .map_err(tls_error)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth())
}

async fn ws_handshake<S>(io: S, host: &str) -> Result<WebSocketStream<S>, TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // Sem porta na URL: o `Host` sai só com o nome, como no `frpc`.
    let mut request = format!("wss://{host}{WS_PATH}").into_client_request().map_err(TransportError::WebSocket)?;
    // Sem `Origin` o `frps` recusa com "null origin" (`checkOrigin` do x/net/websocket).
    let origin = HeaderValue::from_str(&format!("http://{host}"))
        .map_err(|e| TransportError::WebSocket(tungstenite::Error::HttpFormat(e.into())))?;
    request.headers_mut().insert(header::ORIGIN, origin);
    let (ws, _) = tokio_tungstenite::client_async(request, io).await.map_err(TransportError::WebSocket)?;
    Ok(ws)
}

/// Fluxo de bytes sobre WebSocket: cada escrita sai num quadro binário; quadro de texto (`frps` antigo)
/// é lido como bytes.
pub struct WsIo<S> {
    ws: WebSocketStream<S>,
    pending: Bytes,
}

impl<S> WsIo<S> {
    pub fn new(ws: WebSocketStream<S>) -> Self {
        Self { ws, pending: Bytes::new() }
    }
}

fn ws_io_error(e: tungstenite::Error) -> io::Error {
    match e {
        tungstenite::Error::Io(e) => e,
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => io::ErrorKind::BrokenPipe.into(),
        other => io::Error::other(other),
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for WsIo<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while this.pending.is_empty() {
            match ready!(this.ws.poll_next_unpin(cx)) {
                Some(Ok(Message::Binary(data))) => this.pending = data,
                Some(Ok(Message::Text(text))) => this.pending = text.into(),
                Some(Ok(Message::Close(_))) | None => return Poll::Ready(Ok(())),
                // Ping é respondido pelo próprio tungstenite.
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {}
                Some(Err(e)) => return Poll::Ready(Err(ws_io_error(e))),
            }
        }
        let n = this.pending.len().min(buf.remaining());
        buf.put_slice(&this.pending[..n]);
        this.pending.advance(n);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for WsIo<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        ready!(Pin::new(&mut self.ws).poll_ready(cx)).map_err(ws_io_error)?;
        Pin::new(&mut self.ws).start_send(Message::Binary(Bytes::copy_from_slice(buf))).map_err(ws_io_error)?;
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.ws).poll_flush(cx).map_err(ws_io_error)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.ws).poll_close(cx).map_err(ws_io_error)
    }
}

/// Abre streams na sessão; clonável para as conexões de trabalho.
#[derive(Clone)]
pub struct Opener(tokio_yamux::Control);

impl Opener {
    pub async fn open(&self) -> Result<MuxStream, TransportError> {
        self.0.clone().open_stream().await.map_err(TransportError::Mux)
    }
}

/// Sessão yamux de cliente (ids ímpares). Uma tarefa lê a sessão o tempo todo: sem leitura o ping do
/// yamux fica sem resposta e o `frps` derruba a sessão em 10 s. Soltar o `Mux` fecha a conexão.
pub struct Mux {
    opener: Opener,
    down: watch::Receiver<Option<String>>,
    driver: JoinHandle<()>,
}

impl Mux {
    pub fn client<T>(io: T) -> Self
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let config = tokio_yamux::Config { max_stream_window_size: MAX_STREAM_WINDOW, ..Default::default() };
        let mut session = tokio_yamux::Session::new_client(io, config);
        let opener = Opener(session.control());
        let (tx, down) = watch::channel(None);
        let driver = tokio::spawn(async move {
            let cause = loop {
                match session.next().await {
                    // No frp só o cliente abre stream: o que vier do servidor é descartado.
                    Some(Ok(_inbound)) => {}
                    Some(Err(e)) if e.kind() == io::ErrorKind::TimedOut => {
                        break "o servidor do túnel parou de responder ao batimento".to_owned();
                    }
                    Some(Err(e)) => break format!("a sessão do túnel caiu: {e}"),
                    None => break "a sessão do túnel foi encerrada".to_owned(),
                }
            };
            tx.send_replace(Some(cause));
        });
        Self { opener, down, driver }
    }

    pub fn opener(&self) -> Opener {
        self.opener.clone()
    }

    pub async fn open_stream(&self) -> Result<MuxStream, TransportError> {
        self.opener.open().await
    }

    /// Espera a sessão cair e devolve o motivo.
    pub async fn closed(&self) -> String {
        let mut down = self.down.clone();
        match down.wait_for(Option::is_some).await {
            Ok(cause) => cause.clone().unwrap_or_default(),
            Err(_) => "a sessão do túnel foi encerrada".to_owned(),
        }
    }

    /// Avisa o servidor (GoAway) e fecha a sessão; quem espera em `closed` acorda.
    pub async fn close(&self) {
        self.opener.0.clone().close().await;
    }
}

impl Drop for Mux {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::SinkExt;
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio::io::DuplexStream;
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    use tokio::time::timeout;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
    use tokio_tungstenite::tungstenite::protocol::Role;

    use super::*;

    /// Teto generoso: só estoura se o código travar.
    const CEILING: Duration = Duration::from_secs(10);

    async fn ws_pair() -> (WebSocketStream<DuplexStream>, WebSocketStream<DuplexStream>) {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        (client, server)
    }

    #[tokio::test]
    async fn escrita_grande_sai_em_quadros_binarios() {
        let (client, mut server) = ws_pair().await;
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let sent = data.clone();
        let writer = tokio::spawn(async move {
            let mut io = WsIo::new(client);
            io.write_all(&sent).await.unwrap();
            io.flush().await.unwrap();
            io
        });
        let mut got = Vec::new();
        while got.len() < data.len() {
            match timeout(CEILING, server.next()).await.unwrap().unwrap().unwrap() {
                Message::Binary(chunk) => got.extend_from_slice(&chunk),
                other => panic!("quadro não binário: {other:?}"),
            }
        }
        assert_eq!(got, data);
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn texto_e_binario_lidos_como_bytes() {
        let (client, mut server) = ws_pair().await;
        server.send(Message::text("abc")).await.unwrap();
        server.send(Message::binary(vec![0u8, 1, 2])).await.unwrap();
        server.close(None).await.unwrap();
        let mut got = Vec::new();
        timeout(CEILING, WsIo::new(client).read_to_end(&mut got)).await.unwrap().unwrap();
        assert_eq!(got, b"abc\x00\x01\x02");
    }

    /// Raiz de teste e certificado de servidor para "localhost" assinado por ela.
    fn test_pki() -> (CertificateDer<'static>, CertificateDer<'static>, PrivateKeyDer<'static>) {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::DigitalSignature];
        let ca = rcgen::CertifiedIssuer::self_signed(ca_params, ca_key).unwrap();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let mut leaf_params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        leaf_params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = leaf_params.signed_by(&leaf_key, &*ca).unwrap();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
        (ca.der().clone(), leaf.der().clone(), key)
    }

    #[derive(Debug, Default)]
    struct Seen {
        sni: Option<String>,
        alpn: Option<Vec<u8>>,
        path: String,
        host: Option<String>,
        origin: Option<String>,
        protocol: Option<String>,
        extensions: Option<String>,
    }

    fn header_text(req: &Request, name: &str) -> Option<String> {
        req.headers().get(name).map(|v| v.to_str().unwrap().to_owned())
    }

    #[tokio::test]
    async fn handshake_tls_websocket_e_yamux_ate_o_servidor() {
        let (root, leaf, key) = test_pki();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut server_tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf], key)
            .unwrap();
        // O servidor aceitaria h2: se o cliente oferecesse, a negociação escolheria.
        server_tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_tls));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (seen_tx, seen_rx) = oneshot::channel();
        let (stream_tx, stream_rx) = oneshot::channel();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(tcp).await.unwrap();
            let mut seen = Seen {
                sni: tls.get_ref().1.server_name().map(str::to_owned),
                alpn: tls.get_ref().1.alpn_protocol().map(<[u8]>::to_vec),
                ..Seen::default()
            };
            let ws = tokio_tungstenite::accept_hdr_async(tls, |req: &Request, resp: Response| {
                seen.path = req.uri().path().to_owned();
                seen.host = header_text(req, "host");
                seen.origin = header_text(req, "origin");
                seen.protocol = header_text(req, "sec-websocket-protocol");
                seen.extensions = header_text(req, "sec-websocket-extensions");
                Ok(resp)
            })
            .await
            .unwrap();
            seen_tx.send(seen).unwrap();
            let mut session = tokio_yamux::Session::new_server(WsIo::new(ws), tokio_yamux::Config::default());
            let inbound = session.next().await.unwrap().unwrap();
            stream_tx.send(inbound).unwrap();
            tokio::select! {
                _ = stop_rx => {}
                _ = async { while session.next().await.is_some() {} } => {}
            }
        });

        let endpoint = Endpoint { server_addr: "localhost".into(), port, extra_root: Some(root), proxy: None };
        let mux = timeout(CEILING, connect(&endpoint)).await.unwrap().unwrap();
        let mut client = timeout(CEILING, mux.open_stream()).await.unwrap().unwrap();
        client.write_all(b"ping").await.unwrap();
        client.flush().await.unwrap();
        let mut inbound = timeout(CEILING, stream_rx).await.unwrap().unwrap();
        let mut buf = [0u8; 4];
        timeout(CEILING, inbound.read_exact(&mut buf)).await.unwrap().unwrap();
        assert_eq!(&buf, b"ping");
        inbound.write_all(b"pong").await.unwrap();
        inbound.flush().await.unwrap();
        timeout(CEILING, client.read_exact(&mut buf)).await.unwrap().unwrap();
        assert_eq!(&buf, b"pong");

        let seen = seen_rx.await.unwrap();
        assert_eq!(seen.sni.as_deref(), Some("localhost"));
        assert_eq!(seen.alpn, None, "o cliente não pode oferecer ALPN");
        assert_eq!(seen.path, "/~!frp");
        assert_eq!(seen.host.as_deref(), Some("localhost"));
        assert_eq!(seen.origin.as_deref(), Some("http://localhost"));
        assert_eq!(seen.protocol, None);
        assert_eq!(seen.extensions, None);

        // Servidor some: a sessão do cliente avisa que caiu.
        stop_tx.send(()).unwrap();
        server.await.unwrap();
        let cause = timeout(CEILING, mux.closed()).await.expect("a queda da sessão não chegou");
        assert!(!cause.is_empty());
    }

    fn proxy_env(name: &str) -> Option<String> {
        (name == "https_proxy").then(|| format!("http://{}@proxy.local:3128/", "ana:s%40nha"))
    }

    /// Proxy de teste: devolve o pedido recebido e responde com `reply` seguido de `after`.
    fn fake_proxy(mut io: DuplexStream, reply: &'static str, after: &'static [u8]) -> JoinHandle<String> {
        tokio::spawn(async move {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(io.read_u8().await.unwrap());
            }
            io.write_all(reply.as_bytes()).await.unwrap();
            io.write_all(after).await.unwrap();
            String::from_utf8(head).unwrap()
        })
    }

    #[tokio::test]
    async fn connect_pelo_proxy_do_ambiente() {
        let proxy = proxy_from_env(proxy_env).unwrap().unwrap();
        assert_eq!((proxy.host.as_str(), proxy.port), ("proxy.local", 3128));
        let (mut client, server) = tokio::io::duplex(4096);
        let fake = fake_proxy(server, "HTTP/1.1 200 Connection established\r\n\r\n", b"depois");

        timeout(CEILING, proxy_connect(&mut client, &proxy, "connect.example", 443)).await.unwrap().unwrap();
        let head = fake.await.unwrap();
        let mut lines = head.split("\r\n");
        assert_eq!(lines.next(), Some("CONNECT connect.example:443 HTTP/1.1"));
        // base64("ana:s@nha")
        assert!(head.contains("\r\nProxy-Authorization: Basic YW5hOnNAbmhh\r\n"), "{head}");
        // O que vem depois da resposta fica para o TLS.
        let mut rest = [0u8; 6];
        client.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"depois");
    }

    #[tokio::test]
    async fn proxy_que_recusa_vira_erro() {
        let proxy = proxy_from_env(proxy_env).unwrap().unwrap();
        let (mut client, server) = tokio::io::duplex(4096);
        let fake = fake_proxy(server, "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n", b"");
        let err = timeout(CEILING, proxy_connect(&mut client, &proxy, "connect.example", 443)).await.unwrap().unwrap_err();
        fake.await.unwrap();
        assert!(matches!(&err, TransportError::Proxy(msg) if msg.contains("407")), "{err:?}");
    }
}
