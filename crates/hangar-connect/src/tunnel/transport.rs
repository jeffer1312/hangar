//! Transporte até o `frps`: TCP (direto ou pelo proxy HTTP/HTTPS/SOCKS5 do ambiente), TLS verificado, WebSocket
//! em `/~!frp` e yamux por cima, como o `frpc` com `protocol = "wss"`.

use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{ready, Context, Poll};
use std::time::Duration;

use base64::Engine;
use bytes::{Buf, Bytes};
use futures_util::{Sink, StreamExt};
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::{sleep_until, Instant};
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::http::{header, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::WebSocketStream;
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use tokio_util::either::Either;
use tokio_util::io::InspectReader;

/// Stream da sessão; o aberto por este lado segura uma vaga do `Opener` até ser solto.
#[derive(Debug)]
pub struct MuxStream {
    io: Compat<yamux::Stream>,
    _slot: Option<OwnedSemaphorePermit>,
}

impl AsyncRead for MuxStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl AsyncWrite for MuxStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

const WS_PATH: &str = "/~!frp";
/// Teto para TCP, proxy, TLS e WebSocket juntos; o `frpc` dá 10 s só ao TCP.
const DIAL_TIMEOUT: Duration = Duration::from_secs(15);
/// A janela máxima de um stream no `frpc` (`MaxStreamWindowSize`).
const MAX_STREAM_WINDOW: usize = 6 * 1024 * 1024;
/// O `frpc` não limita; cada conexão de visitante ocupa um stream.
const MAX_STREAMS: usize = 512;
/// Streams que este lado abre. Passar de `MAX_STREAMS` derruba a sessão inteira, e o stream solto só
/// sai da conta do yamux quando a sessão processa o fechamento, o que a `drive` faz antes de cada
/// abertura: a folga cobre os fechamentos presos atrás de uma escrita que a rede ainda não aceitou.
const OPEN_LIMIT: usize = MAX_STREAMS - 64;
/// O yamux da libp2p não limita a janela por stream: cada um tem os 256 KiB garantidos e só cresce
/// lendo rápido, dividindo entre todos uma sobra do tamanho da janela de um stream do `frpc`.
const MAX_RECEIVE_WINDOW: usize = MAX_STREAMS * yamux::DEFAULT_CREDIT as usize + MAX_STREAM_WINDOW;
const MAX_PROXY_HEAD: usize = 8192;
/// Mesma ordem de busca dos clientes HTTP; o `frpc` só lia `http_proxy`.
const PROXY_VARS: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];
const NO_PROXY_VARS: [&str; 2] = ["NO_PROXY", "no_proxy"];
const SOCKS_VERSION: u8 = 5;
const SOCKS_NO_AUTH: u8 = 0;
const SOCKS_USER_PASS: u8 = 2;

/// Onde fica o `frps` e como chegar nele.
#[derive(Clone)]
pub struct Endpoint {
    /// Nome do servidor: vai no SNI, no `Host` e no `Origin`.
    pub server_addr: String,
    pub port: u16,
    /// Única raiz aceita, no lugar das do sistema, também para o proxy `https://`; só os testes, com certificado do `rcgen`.
    pub extra_root: Option<CertificateDer<'static>>,
    pub proxy: Option<Proxy>,
    /// A variável do proxy do ambiente que não deu para usar: a falha da conexão direta a cita, sem o valor.
    pub ignored_proxy: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    /// `CONNECT` por HTTP.
    Http,
    /// `CONNECT` por HTTP dentro de TLS com o proxy, como o `frpc` fazia com `https://`.
    Https,
    /// RFC 1928, com usuário e senha pela RFC 1929.
    Socks5,
}

/// Proxy do ambiente que abre o caminho até o `frps`.
#[derive(Clone, PartialEq)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    /// Usuário e senha da URL, já decodificados.
    pub auth: Option<(String, String)>,
}

// Sem a senha: o proxy aparece em log e em erro.
impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("kind", &self.kind)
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
    TooManyStreams,
    Mux(yamux::ConnectionError),
    /// O caminho pelo proxy do ambiente falhou e a conexão direta também.
    ProxyThenDirect { proxy: Box<TransportError>, direct: Box<TransportError> },
    /// A conexão direta falhou com um proxy do ambiente fora de uso.
    Direct { ignored_proxy: &'static str, cause: Box<TransportError> },
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Proxy(msg) => write!(f, "proxy: {msg}"),
            Self::Tcp(e) => write!(f, "não conectou ao servidor do túnel: {e}"),
            Self::Tls(e) => write!(f, "TLS com o servidor do túnel falhou: {e}"),
            Self::WebSocket(e) => write!(f, "o servidor do túnel recusou o WebSocket: {e}"),
            Self::Timeout => f.write_str("o servidor do túnel não respondeu a tempo"),
            Self::TooManyStreams => f.write_str("conexões demais abertas ao mesmo tempo no túnel"),
            Self::Mux(e) => write!(f, "sessão do túnel indisponível: {e}"),
            Self::ProxyThenDirect { proxy, direct } => write!(f, "{proxy}; sem o proxy também falhou: {direct}"),
            Self::Direct { ignored_proxy, cause } => write!(f, "{cause}; proxy do ambiente ignorado ({ignored_proxy})"),
        }
    }
}

impl std::error::Error for TransportError {}

impl TransportError {
    /// A rede ou a VPS está fora. Quem respondeu recusando fica de fora, e o proxy sempre: cada tentativa leva a
    /// senha dele.
    pub fn is_outage(&self) -> bool {
        match self {
            Self::Tcp(_) | Self::Timeout => true,
            // Certificado ou configuração recusados chegam nestes tipos; o resto é a conexão caindo.
            Self::Tls(e) => !matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput | io::ErrorKind::Other),
            // 5xx é o proxy da VPS sem o `frps` atrás dele.
            Self::WebSocket(tungstenite::Error::Http(response)) => response.status().is_server_error(),
            // Conexão que cai no meio do aperto de mão.
            Self::WebSocket(e) => {
                matches!(e, tungstenite::Error::Io(_) | tungstenite::Error::Protocol(ProtocolError::HandshakeIncomplete))
            }
            Self::Direct { cause, .. } => cause.is_outage(),
            Self::Proxy(_) | Self::ProxyThenDirect { .. } | Self::TooManyStreams | Self::Mux(_) => false,
        }
    }
}

/// Primeiro proxy do ambiente que dá para usar para chegar a `target`; o que não dá vira aviso e passa a
/// vez à variável seguinte. Nunca impede a subida: sem nenhum que sirva, a conexão é direta, e o erro traz a
/// primeira variável que ficou de fora para a conexão direta que falhar a citar.
pub fn env_proxy(get: impl Fn(&str) -> Option<String>, target: &str) -> Result<Option<Proxy>, &'static str> {
    if NO_PROXY_VARS.iter().filter_map(|var| get(var)).any(|list| no_proxy_matches(&list, target)) {
        return Ok(None);
    }
    let mut ignored = None;
    for var in PROXY_VARS {
        let Some(raw) = get(var) else { continue };
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        match Proxy::parse(raw) {
            Ok(proxy) => return Ok(Some(proxy)),
            Err(reason) => {
                // O valor pode ter senha: o aviso cita só a variável e o motivo.
                tracing::warn!(var, %reason, "proxy do ambiente sem uso no túnel do Connect");
                ignored.get_or_insert(var);
            }
        }
    }
    ignored.map_or(Ok(None), Err)
}

/// Lista separada por vírgula: o domínio vale para ele e os subdomínios, com ou sem ponto inicial;
/// `*` vale para todos. Entrada com porta vale pelo nome: o túnel só fala com uma porta do servidor.
fn no_proxy_matches(list: &str, host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    list.split(',').map(str::trim).filter(|entry| !entry.is_empty()).any(|entry| {
        let entry = entry
            .rsplit_once(':')
            .filter(|(name, port)| !name.contains(':') && port.parse::<u16>().is_ok())
            .map_or(entry, |(name, _)| name);
        let domain = entry.trim_start_matches('*').trim_start_matches('.').to_ascii_lowercase();
        entry == "*"
            || (!domain.is_empty()
                && (host == domain || host.strip_suffix(domain.as_str()).is_some_and(|rest| rest.ends_with('.'))))
    })
}

impl Proxy {
    /// O motivo do erro não traz o valor: a URL pode ter senha.
    fn parse(raw: &str) -> Result<Self, String> {
        // Sem esquema vale `http://`: o `Url` leria `host:porta` como o esquema `host`.
        let (kind, url) = match raw.split_once("://") {
            None => (ProxyKind::Http, format!("http://{raw}")),
            Some((scheme, _)) => match scheme.to_ascii_lowercase().as_str() {
                "http" => (ProxyKind::Http, raw.to_owned()),
                "https" => (ProxyKind::Https, raw.to_owned()),
                // Nos dois o nome vai ao proxy, que resolve, como no `frpc`.
                "socks5" | "socks5h" => (ProxyKind::Socks5, raw.to_owned()),
                // O que vem antes do `://` num valor malformado pode ser usuário e senha.
                _ => return Err("esquema sem suporte (só http://, https://, socks5:// e socks5h://)".to_owned()),
            },
        };
        let invalid = || "endereço do proxy inválido".to_owned();
        let url = reqwest::Url::parse(&url).map_err(|_| invalid())?;
        let host = url.host_str().filter(|host| !host.is_empty()).ok_or_else(invalid)?;
        // O IPv6 sai entre colchetes, que a conexão não aceita.
        let host = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')).unwrap_or(host);
        let default_port = match kind {
            ProxyKind::Http => 80,
            ProxyKind::Https => 443,
            ProxyKind::Socks5 => 1080,
        };
        // O `Url` guarda usuário e senha ainda codificados.
        let auth = match (url.username(), url.password()) {
            ("", None) => None,
            (user, pass) => Some(decode(user).zip(decode(pass.unwrap_or_default())).ok_or("usuário ou senha com codificação inválida")?),
        };
        Ok(Self { kind, host: host.to_owned(), port: url.port().unwrap_or(default_port), auth })
    }
}

fn decode(part: &str) -> Option<String> {
    percent_encoding::percent_decode_str(part).decode_utf8().ok().map(Into::into)
}

/// Pede ao proxy o caminho até `host:port`. Lê só a resposta dele: o que vem depois é do TLS.
pub async fn proxy_connect<S>(io: &mut S, proxy: &Proxy, host: &str, port: u16) -> Result<(), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    match proxy.kind {
        ProxyKind::Http | ProxyKind::Https => http_connect(io, proxy, host, port).await,
        ProxyKind::Socks5 => socks5_connect(io, proxy, host, port).await,
    }
}

async fn socks5_connect<S>(io: &mut S, proxy: &Proxy, host: &str, port: u16) -> Result<(), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let fail = |e: io::Error| TransportError::Proxy(format!("conversa com o proxy SOCKS5 falhou: {e}"));
    let refused = |msg: &str| TransportError::Proxy(msg.to_owned());
    // Com senha oferece os dois métodos, como o `frpc`; o proxy escolhe.
    let hello: &[u8] = match proxy.auth {
        Some(_) => &[SOCKS_VERSION, 2, SOCKS_NO_AUTH, SOCKS_USER_PASS],
        None => &[SOCKS_VERSION, 1, SOCKS_NO_AUTH],
    };
    io.write_all(hello).await.map_err(fail)?;
    io.flush().await.map_err(fail)?;
    let mut chosen = [0u8; 2];
    io.read_exact(&mut chosen).await.map_err(fail)?;
    if chosen[0] != SOCKS_VERSION {
        return Err(refused("o proxy não respondeu como SOCKS5"));
    }
    match (chosen[1], &proxy.auth) {
        (SOCKS_NO_AUTH, _) => {}
        (SOCKS_USER_PASS, Some((user, pass))) => {
            let (Ok(user_len), Ok(pass_len)) = (u8::try_from(user.len()), u8::try_from(pass.len())) else {
                return Err(refused("usuário ou senha do proxy SOCKS5 com mais de 255 bytes"));
            };
            let mut auth = vec![1, user_len];
            auth.extend_from_slice(user.as_bytes());
            auth.push(pass_len);
            auth.extend_from_slice(pass.as_bytes());
            io.write_all(&auth).await.map_err(fail)?;
            io.flush().await.map_err(fail)?;
            let mut status = [0u8; 2];
            io.read_exact(&mut status).await.map_err(fail)?;
            if status[1] != 0 {
                return Err(refused("o proxy SOCKS5 recusou o usuário e a senha"));
            }
        }
        _ => return Err(refused("o proxy SOCKS5 não aceitou nenhum dos métodos de autenticação")),
    }

    let mut request = vec![SOCKS_VERSION, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            let len = u8::try_from(host.len()).map_err(|_| refused("nome do servidor longo demais para o SOCKS5"))?;
            request.extend_from_slice(&[3, len]);
            request.extend_from_slice(host.as_bytes());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    io.write_all(&request).await.map_err(fail)?;
    io.flush().await.map_err(fail)?;

    // Lida até o fim, endereço de saída incluído, para não sobrar nada antes do TLS.
    let mut head = [0u8; 4];
    io.read_exact(&mut head).await.map_err(fail)?;
    if head[0] != SOCKS_VERSION {
        return Err(refused("o proxy não respondeu como SOCKS5"));
    }
    if head[1] != 0 {
        return Err(TransportError::Proxy(format!("o proxy SOCKS5 recusou o CONNECT (código {})", head[1])));
    }
    let addr_len = match head[3] {
        1 => 4,
        4 => 16,
        3 => usize::from(io.read_u8().await.map_err(fail)?),
        _ => return Err(refused("o proxy SOCKS5 respondeu com endereço de tipo desconhecido")),
    };
    let mut bound = vec![0u8; addr_len + 2];
    io.read_exact(&mut bound).await.map_err(fail)?;
    Ok(())
}

/// A resposta é lida byte a byte para não engolir nada do que vem depois dela.
async fn http_connect<S>(io: &mut S, proxy: &Proxy, host: &str, port: u16) -> Result<(), TransportError>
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
    let ws = match dial_within(endpoint).await {
        Ok(ws) => ws,
        // O `frpc` ignorava as variáveis que o túnel segue: proxy fora do ar ou que corta o WebSocket não deixa o túnel parado.
        Err(proxy) if endpoint.proxy.is_some() => {
            tracing::warn!(error = %proxy, "túnel do Connect não passou pelo proxy do ambiente; tentando direto");
            let direct = Endpoint { proxy: None, ..endpoint.clone() };
            dial_within(&direct)
                .await
                .map_err(|direct| TransportError::ProxyThenDirect { proxy: Box::new(proxy), direct: Box::new(direct) })?
        }
        Err(cause) => {
            return Err(match endpoint.ignored_proxy {
                Some(ignored_proxy) => TransportError::Direct { ignored_proxy, cause: Box::new(cause) },
                None => cause,
            });
        }
    };
    Ok(Mux::client(WsIo::new(ws)))
}

async fn dial_within(endpoint: &Endpoint) -> Result<WebSocketStream<TlsStream<ToFrps>>, TransportError> {
    tokio::time::timeout(DIAL_TIMEOUT, dial(endpoint)).await.unwrap_or_else(|_| Err(TransportError::Timeout))
}

/// Caminho até o `frps` antes do TLS dele: TCP, ou o TLS com um proxy `https://`.
type ToFrps = Either<TcpStream, TlsStream<TcpStream>>;

async fn dial(endpoint: &Endpoint) -> Result<WebSocketStream<TlsStream<ToFrps>>, TransportError> {
    let tls = tls_config(endpoint.extra_root.clone())?;
    let name = ServerName::try_from(endpoint.server_addr.clone())
        .map_err(|e| TransportError::Tls(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
    let host = endpoint.server_addr.as_str();
    let io = match &endpoint.proxy {
        Some(proxy) => {
            let mut tcp = TcpStream::connect((proxy.host.as_str(), proxy.port)).await.map_err(|e| {
                TransportError::Proxy(format!("não conectou ao proxy {}:{}: {e}", proxy.host, proxy.port))
            })?;
            hangar_core::net::nodelay(&mut tcp);
            let mut io = match proxy.kind {
                ProxyKind::Https => Either::Right(proxy_tls(tls.clone(), proxy, tcp).await?),
                ProxyKind::Http | ProxyKind::Socks5 => Either::Left(tcp),
            };
            proxy_connect(&mut io, proxy, host, endpoint.port).await?;
            io
        }
        None => {
            let mut tcp = TcpStream::connect((host, endpoint.port)).await.map_err(TransportError::Tcp)?;
            hangar_core::net::nodelay(&mut tcp);
            Either::Left(tcp)
        }
    };
    let tls = tokio_rustls::TlsConnector::from(tls).connect(name, io).await.map_err(TransportError::Tls)?;
    ws_handshake(tls, host).await
}

/// Mesma conferência do certificado do `frps`, com o nome do proxy.
async fn proxy_tls(
    tls: Arc<rustls::ClientConfig>,
    proxy: &Proxy,
    tcp: TcpStream,
) -> Result<TlsStream<TcpStream>, TransportError> {
    let fail = |e: io::Error| TransportError::Proxy(format!("TLS com o proxy {}:{} falhou: {e}", proxy.host, proxy.port));
    let name = ServerName::try_from(proxy.host.clone()).map_err(|e| fail(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
    tokio_rustls::TlsConnector::from(tls).connect(name, tcp).await.map_err(fail)
}

/// As raízes do sistema são lidas uma vez por processo; erro não fica guardado e a próxima ligação
/// tenta de novo.
fn tls_config(extra_root: Option<CertificateDer<'static>>) -> Result<Arc<rustls::ClientConfig>, TransportError> {
    static SYSTEM: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if extra_root.is_some() {
        return build_tls(extra_root).map(Arc::new);
    }
    if let Some(config) = SYSTEM.get() {
        return Ok(config.clone());
    }
    let config = Arc::new(build_tls(None)?);
    Ok(SYSTEM.get_or_init(|| config).clone())
}

// `alpn_protocols` fica vazio: com `h2` oferecido quem atende na 443 pode escolher HTTP/2, e o
// WebSocket só sobe por HTTP/1.1.
fn build_tls(extra_root: Option<CertificateDer<'static>>) -> Result<rustls::ClientConfig, TransportError> {
    hangar_core::net::platform_tls(extra_root).map_err(|e| TransportError::Tls(io::Error::other(e)))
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

/// Pedido de stream novo à tarefa da sessão.
type OpenRequest = oneshot::Sender<yamux::Result<yamux::Stream>>;

fn mux_closed() -> TransportError {
    TransportError::Mux(yamux::ConnectionError::Closed)
}

/// Abre streams na sessão; clonável para as conexões de trabalho.
#[derive(Clone)]
pub struct Opener {
    requests: mpsc::UnboundedSender<OpenRequest>,
    slots: Arc<Semaphore>,
    down: watch::Receiver<Option<String>>,
}

impl Opener {
    /// Sem vaga, falha só esta abertura; a sessão e os outros streams seguem.
    pub async fn open(&self) -> Result<MuxStream, TransportError> {
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| TransportError::TooManyStreams)?;
        let (reply, opened) = oneshot::channel();
        self.requests.send(reply).map_err(|_| mux_closed())?;
        let stream = opened.await.map_err(|_| mux_closed())?.map_err(TransportError::Mux)?;
        Ok(MuxStream { io: stream.compat(), _slot: Some(slot) })
    }

    /// Espera a sessão cair e devolve o motivo.
    pub async fn closed(&self) -> String {
        let mut down = self.down.clone();
        match down.wait_for(Option::is_some).await {
            Ok(cause) => cause.clone().unwrap_or_default(),
            Err(_) => "a sessão do túnel foi encerrada".to_owned(),
        }
    }
}

/// Sessão yamux de cliente (ids ímpares). Uma tarefa lê a sessão o tempo todo, mesmo com stream
/// que ninguém lê: sem leitura o ping do yamux fica sem resposta e o `frps` derruba a sessão.
/// Soltar o `Mux` fecha a conexão.
pub struct Mux {
    opener: Opener,
    /// Quando chegou o último byte, de qualquer stream.
    heard: watch::Receiver<Instant>,
    driver: JoinHandle<()>,
}

impl Mux {
    pub fn client<T>(io: T) -> Self
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Self::spawn(io, yamux::Mode::Client, None)
    }

    /// Lado do `frps`, para o falso dos testes: os streams que o cliente abre chegam pelo canal.
    #[cfg(any(test, feature = "test-frps"))]
    pub fn server<T>(io: T) -> (Self, mpsc::UnboundedReceiver<MuxStream>)
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (inbound_tx, inbound) = mpsc::unbounded_channel();
        (Self::spawn(io, yamux::Mode::Server, Some(inbound_tx)), inbound)
    }

    fn spawn<T>(io: T, mode: yamux::Mode, inbound: Option<mpsc::UnboundedSender<MuxStream>>) -> Self
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let mut config = yamux::Config::default();
        config.set_max_num_streams(MAX_STREAMS).set_max_connection_receive_window(Some(MAX_RECEIVE_WINDOW));
        let (heard_tx, heard) = watch::channel(Instant::now());
        let io = InspectReader::new(io, move |_: &[u8]| {
            heard_tx.send_replace(Instant::now());
        });
        let connection = yamux::Connection::new(io.compat(), config, mode);
        let (requests_tx, requests) = mpsc::unbounded_channel();
        let (down_tx, down) = watch::channel(None);
        let driver = tokio::spawn(async move {
            let cause = drive(connection, requests, inbound).await;
            down_tx.send_replace(Some(cause));
        });
        let opener = Opener { requests: requests_tx, slots: Arc::new(Semaphore::new(OPEN_LIMIT)), down };
        Self { opener, heard, driver }
    }

    pub fn opener(&self) -> Opener {
        self.opener.clone()
    }

    pub async fn open_stream(&self) -> Result<MuxStream, TransportError> {
        self.opener.open().await
    }

    /// Espera a sessão cair e devolve o motivo.
    pub async fn closed(&self) -> String {
        self.opener.closed().await
    }

    /// Espera a conexão passar `limit` sem receber nenhum byte.
    pub async fn silent_for(&self, limit: Duration) {
        loop {
            let due = *self.heard.borrow() + limit;
            if Instant::now() >= due {
                return;
            }
            sleep_until(due).await;
        }
    }
}

impl Drop for Mux {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

/// A `Connection` da libp2p não é compartilhável: só esta tarefa a toca, e os pedidos chegam por canal.
async fn drive<T>(
    mut connection: yamux::Connection<Compat<T>>,
    mut requests: mpsc::UnboundedReceiver<OpenRequest>,
    inbound: Option<mpsc::UnboundedSender<MuxStream>>,
) -> String
where
    T: AsyncRead + AsyncWrite + Unpin,
{
    let mut opening = VecDeque::<OpenRequest>::new();
    let mut closing = false;
    std::future::poll_fn(|cx| {
        while !closing {
            match requests.poll_recv(cx) {
                Poll::Ready(Some(reply)) => opening.push_back(reply),
                // Sem `Mux` nem `Opener` vivos, ninguém mais usa a sessão.
                Poll::Ready(None) => closing = true,
                Poll::Pending => break,
            }
        }
        if closing {
            return match ready!(connection.poll_close(cx)) {
                Ok(()) => Poll::Ready("a sessão do túnel foi encerrada".to_owned()),
                Err(e) => Poll::Ready(format!("a sessão do túnel caiu: {e}")),
            };
        }
        // Lê antes de cada abertura: é a leitura que tira da tabela do yamux os streams já soltos,
        // e a tabela cheia derruba a sessão. E lê depois: o stream novo só passa a ser ouvido aí.
        loop {
            if let Poll::Ready(cause) = read_inbound(&mut connection, inbound.as_ref(), cx) {
                return Poll::Ready(cause);
            }
            let Some(reply) = opening.front() else { return Poll::Pending };
            if reply.is_closed() {
                opening.pop_front();
                continue;
            }
            let Poll::Ready(result) = connection.poll_new_outbound(cx) else { return Poll::Pending };
            if let Some(reply) = opening.pop_front() {
                let _ = reply.send(result);
            }
        }
    })
    .await
}

/// Lê a sessão até não haver mais nada; `Ready` só com o motivo da queda.
fn read_inbound<T>(
    connection: &mut yamux::Connection<Compat<T>>,
    inbound: Option<&mpsc::UnboundedSender<MuxStream>>,
    cx: &mut Context<'_>,
) -> Poll<String>
where
    T: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        match connection.poll_next_inbound(cx) {
            Poll::Ready(Some(Ok(stream))) => {
                // No frp só o cliente abre stream: no cliente o que vier do servidor é descartado.
                if let Some(inbound) = inbound {
                    let _ = inbound.send(MuxStream { io: stream.compat(), _slot: None });
                }
            }
            Poll::Ready(Some(Err(e))) => return Poll::Ready(format!("a sessão do túnel caiu: {e}")),
            Poll::Ready(None) => return Poll::Ready("a sessão do túnel foi encerrada".to_owned()),
            Poll::Pending => return Poll::Pending,
        }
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

    #[test]
    fn only_a_missing_server_counts_as_an_outage() {
        let http = |status: u16| {
            let response = tungstenite::http::Response::builder().status(status).body(None).unwrap();
            TransportError::WebSocket(tungstenite::Error::Http(Box::new(response)))
        };
        let io = |kind: io::ErrorKind| io::Error::from(kind);
        let direct = |cause| TransportError::Direct { ignored_proxy: "HTTPS_PROXY", cause: Box::new(cause) };
        for outage in [
            TransportError::Timeout,
            TransportError::Tcp(io(io::ErrorKind::ConnectionRefused)),
            TransportError::Tls(io(io::ErrorKind::UnexpectedEof)),
            http(502),
            direct(TransportError::Timeout),
        ] {
            assert!(outage.is_outage(), "{outage:?}");
        }
        let by_proxy = TransportError::ProxyThenDirect {
            proxy: Box::new(TransportError::Proxy("407".to_owned())),
            direct: Box::new(TransportError::Timeout),
        };
        for refusal in [TransportError::Tls(io(io::ErrorKind::InvalidData)), http(403), http(429), direct(http(403)), by_proxy] {
            assert!(!refusal.is_outage(), "{refusal:?}");
        }
    }

    async fn ws_pair() -> (WebSocketStream<DuplexStream>, WebSocketStream<DuplexStream>) {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        (client, server)
    }

    #[tokio::test]
    async fn large_write_goes_out_as_binary_frames() {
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
    async fn text_and_binary_read_as_bytes() {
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

    /// O `frps` que aceita o TCP e não responde ao aperto de mão não pode prender a ligação.
    #[tokio::test]
    async fn silent_server_after_tcp_times_out_the_dial() {
        let (root, _, _) = test_pki();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (hello_tx, hello_rx) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let mut first = [0u8; 1];
            tcp.read_exact(&mut first).await.unwrap();
            hello_tx.send(()).unwrap();
            std::future::pending::<()>().await;
            drop(tcp);
        });

        let endpoint = Endpoint { server_addr: "localhost".into(), port, extra_root: Some(root), proxy: None, ignored_proxy: None };
        let attempt = tokio::spawn(async move { connect(&endpoint).await.err() });
        timeout(CEILING, hello_rx).await.unwrap().unwrap();
        // O relógio para só com o cliente já esperando a resposta do TLS.
        tokio::time::pause();
        tokio::time::advance(DIAL_TIMEOUT).await;
        let failed = timeout(CEILING, attempt).await.expect("a ligação ficou presa no aperto de mão").unwrap();
        assert!(matches!(failed, Some(TransportError::Timeout)), "{failed:?}");
        server.abort();
    }

    #[tokio::test]
    async fn tls_websocket_and_yamux_handshake_reach_the_server() {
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
            let (session, mut streams) = Mux::server(WsIo::new(ws));
            stream_tx.send(streams.recv().await.unwrap()).unwrap();
            let _ = stop_rx.await;
            drop(session);
        });

        let endpoint = Endpoint { server_addr: "localhost".into(), port, extra_root: Some(root), proxy: None, ignored_proxy: None };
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

    fn tls_acceptor(leaf: CertificateDer<'static>, key: PrivateKeyDer<'static>) -> tokio_rustls::TlsAcceptor {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf], key)
            .unwrap();
        tokio_rustls::TlsAcceptor::from(Arc::new(config))
    }

    /// Proxy `https://` de teste: TLS com o certificado dado, lê o CONNECT, responde 200 e liga o resto à
    /// porta `upstream`. Devolve o SNI e o pedido recebidos.
    fn fake_https_proxy(
        listener: TcpListener,
        acceptor: tokio_rustls::TlsAcceptor,
        upstream: u16,
    ) -> JoinHandle<io::Result<(Option<String>, String)>> {
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await?;
            let mut tls = acceptor.accept(tcp).await?;
            let sni = tls.get_ref().1.server_name().map(str::to_owned);
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(tls.read_u8().await?);
            }
            tls.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
            tls.flush().await?;
            let mut upstream = TcpStream::connect(("127.0.0.1", upstream)).await?;
            tokio::spawn(async move {
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut upstream).await;
            });
            Ok((sni, String::from_utf8_lossy(&head).into_owned()))
        })
    }

    /// `https://` no ambiente: TLS até o proxy antes do CONNECT, e o TLS do `frps` por dentro dele.
    #[tokio::test]
    async fn https_proxy_carries_the_frps_tls_inside_its_own() {
        let (root, leaf, key) = test_pki();
        let acceptor = tls_acceptor(leaf, key);
        let frps = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let frps_port = frps.local_addr().unwrap().port();
        let frps_acceptor = acceptor.clone();
        let (frps_tx, frps_rx) = oneshot::channel();
        let frps_task = tokio::spawn(async move {
            let (tcp, _) = frps.accept().await.unwrap();
            let tls = frps_acceptor.accept(tcp).await.unwrap();
            let sni = tls.get_ref().1.server_name().map(str::to_owned);
            let ws = tokio_tungstenite::accept_async(tls).await.unwrap();
            frps_tx.send(sni).unwrap();
            std::future::pending::<()>().await;
            drop(ws);
        });
        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_task = fake_https_proxy(proxy_listener, acceptor, frps_port);

        let raw = format!("https://localhost:{proxy_port}");
        let proxy = proxy_from_env(vars(vec![("HTTPS_PROXY", raw)]), "localhost").expect("proxy https:// ficou sem uso");
        let endpoint = Endpoint { server_addr: "localhost".into(), port: frps_port, extra_root: Some(root), proxy: Some(proxy), ignored_proxy: None };
        timeout(CEILING, connect(&endpoint)).await.unwrap().unwrap();

        let (proxy_sni, head) = timeout(CEILING, proxy_task).await.unwrap().unwrap().unwrap();
        assert_eq!(proxy_sni.as_deref(), Some("localhost"));
        assert!(head.starts_with(&format!("CONNECT localhost:{frps_port} HTTP/1.1\r\n")), "{head}");
        assert_eq!(timeout(CEILING, frps_rx).await.unwrap().unwrap().as_deref(), Some("localhost"));
        frps_task.abort();
    }

    /// O certificado do proxy `https://` é conferido: assinado por outra raiz, nada sai para ele.
    #[tokio::test]
    async fn https_proxy_with_an_untrusted_certificate_is_refused() {
        let (root, _, _) = test_pki();
        let (_, other_leaf, other_key) = test_pki();
        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_task = fake_https_proxy(proxy_listener, tls_acceptor(other_leaf, other_key), 9);

        let raw = format!("https://localhost:{proxy_port}");
        let proxy = proxy_from_env(vars(vec![("HTTPS_PROXY", raw)]), "localhost").expect("proxy https:// ficou sem uso");
        let endpoint = Endpoint { server_addr: "localhost".into(), port: 9, extra_root: Some(root), proxy: Some(proxy), ignored_proxy: None };
        let err = timeout(CEILING, connect(&endpoint)).await.unwrap().err();
        assert!(
            matches!(&err, Some(TransportError::ProxyThenDirect { proxy, .. }) if matches!(proxy.as_ref(), TransportError::Proxy(msg) if msg.contains("TLS com o proxy"))),
            "{err:?}"
        );
        assert!(timeout(CEILING, proxy_task).await.unwrap().unwrap().is_err(), "o proxy recebeu o CONNECT");
    }

    /// Proxy do ambiente fora do ar (um Fiddler desligado, por exemplo): o túnel tenta direto em vez de ficar parado.
    #[tokio::test]
    async fn dead_environment_proxy_falls_back_to_direct() {
        let (root, leaf, key) = test_pki();
        let acceptor = tls_acceptor(leaf, key);
        let frps = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let frps_port = frps.local_addr().unwrap().port();
        let frps_task = tokio::spawn(async move {
            let (tcp, _) = frps.accept().await.unwrap();
            let tls = acceptor.accept(tcp).await.unwrap();
            let ws = tokio_tungstenite::accept_async(tls).await.unwrap();
            std::future::pending::<()>().await;
            drop(ws);
        });
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = closed.local_addr().unwrap().port();
        drop(closed);
        let proxy = proxy_from_env(vars(vec![("HTTPS_PROXY", format!("http://127.0.0.1:{proxy_port}"))]), "localhost").unwrap();
        let endpoint = Endpoint { server_addr: "localhost".into(), port: frps_port, extra_root: Some(root), proxy: Some(proxy), ignored_proxy: None };
        timeout(CEILING, connect(&endpoint)).await.unwrap().expect("com o proxy fora do ar o túnel não tentou direto");
        frps_task.abort();
    }

    /// Stream que ninguém lê não pode parar a sessão: o `frps` derruba tudo se o ping do yamux
    /// ficar sem resposta, e o Go guarda os dados de cada stream até a janela.
    #[tokio::test]
    async fn stream_without_reader_does_not_block_the_others() {
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let mux = Mux::client(client_io);
        let (_server, mut inbound) = Mux::server(server_io);

        let mut stalled = timeout(CEILING, mux.open_stream()).await.unwrap().unwrap();
        stalled.write_all(b"a").await.unwrap();
        stalled.flush().await.unwrap();
        let mut alive = timeout(CEILING, mux.open_stream()).await.unwrap().unwrap();
        alive.write_all(b"b").await.unwrap();
        alive.flush().await.unwrap();
        let mut server_stalled = timeout(CEILING, inbound.recv()).await.unwrap().unwrap();
        let mut server_alive = timeout(CEILING, inbound.recv()).await.unwrap().unwrap();
        let mut first = [0u8; 1];
        server_stalled.read_exact(&mut first).await.unwrap();
        server_alive.read_exact(&mut first).await.unwrap();

        // 1 MiB em quadros de 16 KiB no stream que o cliente não lê; o servidor espera pela janela.
        const CHUNK: usize = 16 * 1024;
        const TOTAL: usize = 1024 * 1024;
        const WINDOW_CHUNKS: usize = 256 * 1024 / CHUNK;
        let (sent_tx, mut sent) = tokio::sync::watch::channel(0usize);
        let flood = tokio::spawn(async move {
            for i in 0..TOTAL / CHUNK {
                server_stalled.write_all(&[i as u8; CHUNK]).await.unwrap();
                server_stalled.flush().await.unwrap();
                sent_tx.send_replace(i + 1);
            }
            server_stalled
        });
        // A janela inicial inteira (16 quadros) sai antes do stream lido.
        timeout(CEILING, sent.wait_for(|n| *n >= WINDOW_CHUNKS)).await.unwrap().unwrap();
        server_alive.write_all(b"vivo").await.unwrap();
        server_alive.flush().await.unwrap();
        let mut got = [0u8; 4];
        timeout(CEILING, alive.read_exact(&mut got)).await.expect("o stream lido ficou preso atrás do parado").unwrap();
        assert_eq!(&got, b"vivo");

        // Lido depois, o stream parado entrega tudo, na ordem.
        let mut data = vec![0u8; TOTAL];
        timeout(CEILING, stalled.read_exact(&mut data)).await.unwrap().unwrap();
        assert!(data.chunks(CHUNK).enumerate().all(|(i, chunk)| chunk.iter().all(|&b| b == i as u8)));
        let _server_stalled = timeout(CEILING, flood).await.unwrap().unwrap();
    }

    /// Passar do teto do yamux derruba a sessão inteira: quem segura conexões paradas no host público
    /// não pode levar junto o canal de controle.
    #[tokio::test]
    async fn streams_past_the_limit_fail_without_dropping_control() {
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let mux = Mux::client(client_io);
        let (_server, mut inbound) = Mux::server(server_io);
        let mut control = timeout(CEILING, mux.open_stream()).await.unwrap().unwrap();
        control.write_all(b"c").await.unwrap();
        control.flush().await.unwrap();
        let mut server_control = timeout(CEILING, inbound.recv()).await.unwrap().unwrap();
        // Como o `frps`, o servidor confirma cada stream novo; aqui o ACK vai na primeira escrita.
        let acker = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Some(mut stream) = inbound.recv().await {
                let _ = stream.write_all(b"a").await;
                let _ = stream.flush().await;
                held.push(stream);
            }
        });

        let mut opened = Vec::new();
        let mut refused = 0;
        for _ in 0..MAX_STREAMS {
            match timeout(CEILING, mux.open_stream()).await.expect("abrir o stream travou") {
                Ok(mut stream) => {
                    stream.write_all(b"w").await.unwrap();
                    stream.flush().await.unwrap();
                    opened.push(stream);
                }
                Err(_) => refused += 1,
            }
        }
        assert!(refused > 0, "nenhuma abertura passou do teto");
        control.write_all(b"vivo").await.expect("o canal de controle caiu");
        control.flush().await.expect("o canal de controle caiu");
        let mut got = [0u8; 5];
        timeout(CEILING, server_control.read_exact(&mut got)).await.unwrap().unwrap();
        assert_eq!(&got, b"cvivo");

        // O stream solto devolve a vaga.
        drop(opened.pop());
        let again = timeout(CEILING, mux.open_stream()).await.unwrap();
        assert!(again.is_ok(), "a vaga do stream solto não voltou");
        acker.abort();
    }

    /// A vaga volta assim que o stream é solto, mas a entrada só sai da tabela do yamux quando a
    /// sessão processa o fechamento: uma rajada de aberturas não pode encher a tabela antes disso.
    #[tokio::test]
    async fn burst_of_opens_after_releases_keeps_the_session() {
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let mux = Mux::client(client_io);
        let (_server, mut inbound) = Mux::server(server_io);
        let mut control = timeout(CEILING, mux.open_stream()).await.unwrap().unwrap();
        control.write_all(b"c").await.unwrap();
        control.flush().await.unwrap();
        let mut server_control = timeout(CEILING, inbound.recv()).await.unwrap().unwrap();
        let acker = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Some(mut stream) = inbound.recv().await {
                let _ = stream.write_all(b"a").await;
                let _ = stream.flush().await;
                held.push(stream);
            }
        });

        let mut opened = Vec::new();
        for _ in 1..OPEN_LIMIT {
            let mut stream = timeout(CEILING, mux.open_stream()).await.unwrap().unwrap();
            stream.write_all(b"w").await.unwrap();
            stream.flush().await.unwrap();
            opened.push(stream);
        }
        // Todos confirmados pelo servidor antes de soltar.
        for stream in &mut opened {
            let mut ack = [0u8; 1];
            timeout(CEILING, stream.read_exact(&mut ack)).await.unwrap().unwrap();
        }

        // Mais que a folga entre `OPEN_LIMIT` e `MAX_STREAMS`, tudo antes da sessão rodar de novo.
        let burst = MAX_STREAMS - OPEN_LIMIT + 1;
        opened.truncate(opened.len() - burst);
        let reopened = timeout(CEILING, futures_util::future::join_all((0..burst).map(|_| mux.open_stream())))
            .await
            .expect("abrir o stream travou");
        let failed: Vec<String> = reopened.iter().filter_map(|r| r.as_ref().err().map(ToString::to_string)).collect();
        assert!(failed.is_empty(), "{failed:?}");
        control.write_all(b"vivo").await.expect("o canal de controle caiu");
        control.flush().await.expect("o canal de controle caiu");
        let mut got = [0u8; 5];
        timeout(CEILING, server_control.read_exact(&mut got)).await.unwrap().unwrap();
        assert_eq!(&got, b"cvivo");
        acker.abort();
    }

    /// Num valor malformado o que vem antes do `://` pode ser usuário e senha: o motivo não o repete.
    #[test]
    fn unsupported_scheme_reason_does_not_repeat_the_value() {
        let raw = format!("{}://word@proxy.example:8080", "alice:secret");
        let reason = Proxy::parse(&raw).unwrap_err();
        assert!(!reason.contains("alice") && !reason.contains("secret"), "{reason}");
        assert_eq!(env_proxy(vars(vec![("HTTPS_PROXY", raw)]), "connect.example"), Err("HTTPS_PROXY"));
    }

    fn proxy_from_env(get: impl Fn(&str) -> Option<String>, target: &str) -> Option<Proxy> {
        env_proxy(get, target).ok().flatten()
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
    async fn connect_through_the_environment_proxy() {
        let proxy = proxy_from_env(proxy_env, "connect.example").unwrap();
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
    async fn refusing_proxy_becomes_error() {
        let proxy = proxy_from_env(proxy_env, "connect.example").unwrap();
        let (mut client, server) = tokio::io::duplex(4096);
        let fake = fake_proxy(server, "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n", b"");
        let err = timeout(CEILING, proxy_connect(&mut client, &proxy, "connect.example", 443)).await.unwrap().unwrap_err();
        fake.await.unwrap();
        assert!(matches!(&err, TransportError::Proxy(msg) if msg.contains("407")), "{err:?}");
    }

    fn vars(vars: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
        move |name| vars.iter().find(|(var, _)| *var == name).map(|(_, value)| value.clone())
    }

    #[test]
    fn ignored_proxy_names_only_the_variable() {
        let ignored = env_proxy(vars(vec![("HTTPS_PROXY", format!("ftp://{}@proxy.local", "usuario:senha-secreta"))]), "connect.example");
        assert_eq!(ignored, Err("HTTPS_PROXY"));
        let used = env_proxy(vars(vec![("HTTPS_PROXY", "http://proxy.local:3128".into())]), "connect.example");
        assert!(used.is_ok_and(|proxy| proxy.is_some()));
    }

    #[tokio::test]
    async fn failed_direct_connection_cites_the_ignored_proxy() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let endpoint =
            Endpoint { server_addr: "127.0.0.1".into(), port, extra_root: None, proxy: None, ignored_proxy: Some("HTTPS_PROXY") };
        let error = connect(&endpoint).await.err().expect("a porta fechada aceitou a conexão").to_string();
        assert!(error.contains("proxy do ambiente ignorado (HTTPS_PROXY)"), "{error}");
    }

    #[test]
    fn unsupported_proxy_falls_through_to_the_next_variable() {
        let env = vars(vec![
            ("HTTPS_PROXY", format!("ntlm://{}@proxy.local:3129", "user:pass")),
            ("http_proxy", "http://corp.local:3128".into()),
        ]);
        let proxy = env_proxy(env, "connect.example").map(|proxy| proxy.map(|p| (p.host, p.port)));
        assert_eq!(proxy, Ok(Some(("corp.local".to_owned(), 3128))));
    }

    /// O `frpc` aceitava esses e o túnel não: viram conexão direta, nunca erro.
    #[test]
    fn unsupported_proxy_becomes_direct_connection() {
        for raw in ["ntlm://proxy.local:3128", "http://proxy.local:porta"] {
            let proxy = proxy_from_env(vars(vec![("HTTPS_PROXY", raw.to_owned())]), "connect.example");
            assert!(proxy.is_none(), "{raw}: {proxy:?}");
        }
    }

    #[test]
    fn proxy_parse_reads_host_port_and_user() {
        let parsed = |raw: &str| Proxy::parse(raw).map(|p| (p.kind, p.host, p.port, p.auth));
        let auth = Some(("ana".to_owned(), "s@nha".to_owned()));
        let userinfo = "ana:s%40nha";
        assert_eq!(parsed("proxy.local"), Ok((ProxyKind::Http, "proxy.local".to_owned(), 80, None)));
        assert_eq!(parsed(&format!("{userinfo}@proxy.local:3128")), Ok((ProxyKind::Http, "proxy.local".to_owned(), 3128, auth.clone())));
        assert_eq!(parsed("http://[::1]"), Ok((ProxyKind::Http, "::1".to_owned(), 80, None)));
        assert_eq!(parsed("socks5://[::1]:1081"), Ok((ProxyKind::Socks5, "::1".to_owned(), 1081, None)));
        assert_eq!(parsed("HTTPS://proxy.local"), Ok((ProxyKind::Https, "proxy.local".to_owned(), 443, None)));
        assert_eq!(parsed(&format!("SOCKS5H://{userinfo}@proxy.local")), Ok((ProxyKind::Socks5, "proxy.local".to_owned(), 1080, auth)));
        let bad_encoding = format!("http://{}@proxy.local", "ana:%ff");
        for bad in ["http://", "http://:3128", "http://proxy.local:99999", &bad_encoding] {
            assert!(parsed(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn no_proxy_by_domain_suffix() {
        let target = "connect.hangar.dev.br";
        let with = |no_proxy: &str| {
            proxy_from_env(
                vars(vec![("HTTPS_PROXY", "http://corp.local:3128".into()), ("no_proxy", no_proxy.into())]),
                target,
            )
        };
        for direct in ["*", "hangar.dev.br", ".hangar.dev.br", "*.hangar.dev.br", "x.local, CONNECT.Hangar.dev.br", "hangar.dev.br:443", "connect.hangar.dev.br:443"] {
            assert!(with(direct).is_none(), "{direct}");
        }
        for proxied in ["evilhangar.dev.br", "outro.hangar.dev.br", "", " , "] {
            assert!(with(proxied).is_some(), "{proxied:?}");
        }
    }

    /// Lado do proxy SOCKS5: confere cada pedido contra os bytes esperados e responde o que o teste manda.
    fn fake_socks5(mut io: DuplexStream, script: Vec<(Vec<u8>, Vec<u8>)>) -> JoinHandle<()> {
        tokio::spawn(async move {
            for (expected, reply) in script {
                let mut got = vec![0u8; expected.len()];
                io.read_exact(&mut got).await.unwrap();
                assert_eq!(got, expected);
                io.write_all(&reply).await.unwrap();
            }
        })
    }

    /// CONNECT do SOCKS5 para `connect.example:443`, pelo nome.
    fn socks5_connect_request() -> Vec<u8> {
        let mut request = vec![5, 1, 0, 3, 15];
        request.extend_from_slice(b"connect.example");
        request.extend_from_slice(&[0x01, 0xBB]);
        request
    }

    #[tokio::test]
    async fn socks5_without_password_opens_the_path() {
        let proxy = proxy_from_env(vars(vec![("HTTPS_PROXY", "socks5://proxy.local".into())]), "connect.example").unwrap();
        assert_eq!((proxy.kind, proxy.host.as_str(), proxy.port), (ProxyKind::Socks5, "proxy.local", 1080));
        let (mut client, server) = tokio::io::duplex(4096);
        let mut reply = vec![5, 0, 0, 1, 10, 0, 0, 1, 0x1F, 0x90];
        reply.extend_from_slice(b"depois");
        let fake = fake_socks5(server, vec![(vec![5, 1, 0], vec![5, 0]), (socks5_connect_request(), reply)]);

        timeout(CEILING, proxy_connect(&mut client, &proxy, "connect.example", 443)).await.unwrap().unwrap();
        timeout(CEILING, fake).await.unwrap().unwrap();
        // O que vem depois da resposta fica para o TLS.
        let mut rest = [0u8; 6];
        client.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"depois");
    }

    #[tokio::test]
    async fn socks5_with_user_and_password() {
        let url = format!("socks5h://{}@proxy.local:1081", "ana:s%40nha");
        let proxy = proxy_from_env(vars(vec![("http_proxy", url)]), "connect.example").unwrap();
        assert_eq!((proxy.kind, proxy.port), (ProxyKind::Socks5, 1081));
        let (mut client, server) = tokio::io::duplex(4096);
        let mut auth = vec![1, 3];
        auth.extend_from_slice(b"ana");
        auth.push(5);
        auth.extend_from_slice(b"s@nha");
        // Endereço de saída pelo nome: o tamanho vem no primeiro byte.
        let mut reply = vec![5, 0, 0, 3, 4];
        reply.extend_from_slice(b"prxy");
        reply.extend_from_slice(&[0, 80]);
        reply.extend_from_slice(b"depois");
        let fake = fake_socks5(
            server,
            vec![(vec![5, 2, 0, 2], vec![5, 2]), (auth, vec![1, 0]), (socks5_connect_request(), reply)],
        );

        timeout(CEILING, proxy_connect(&mut client, &proxy, "connect.example", 443)).await.unwrap().unwrap();
        timeout(CEILING, fake).await.unwrap().unwrap();
        let mut rest = [0u8; 6];
        client.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"depois");
    }

    #[tokio::test]
    async fn refusing_socks5_becomes_error() {
        let proxy = proxy_from_env(vars(vec![("HTTPS_PROXY", "socks5://proxy.local".into())]), "connect.example").unwrap();
        let (mut client, server) = tokio::io::duplex(4096);
        // Código 5: conexão recusada pelo destino.
        let fake = fake_socks5(
            server,
            vec![(vec![5, 1, 0], vec![5, 0]), (socks5_connect_request(), vec![5, 5, 0, 1, 0, 0, 0, 0, 0, 0])],
        );
        let err = timeout(CEILING, proxy_connect(&mut client, &proxy, "connect.example", 443)).await.unwrap().unwrap_err();
        timeout(CEILING, fake).await.unwrap().unwrap();
        assert!(matches!(&err, TransportError::Proxy(msg) if msg.contains("CONNECT")), "{err:?}");
    }
}
