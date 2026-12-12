//! Conexões de trabalho: o `frps` pede uma, o cliente abre um stream e, quando o visitante chega, o
//! stream é emendado ao Caddy local, com o endereço do visitante num cabeçalho PROXY v2.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::codec::{self, Decoder, Msg, NewWorkConn, StartWorkConn};
use super::control::WorkRequest;
use super::transport::MuxStream;
use super::Site;
use crate::config::CADDY_HTTPS_PORT;

/// O `frpc` dá 10 s para a conexão local.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(10);
const COPY_BUFFER: usize = 16 * 1024;
/// Assinatura do PROXY v2 (seção 2.2 da especificação do HAProxy).
const SIGNATURE: [u8; 12] = *b"\r\n\r\n\0\r\nQUIT\n";
/// Versão 2, comando PROXY.
const VERSION_PROXY: u8 = 0x21;
const TCP_V4: u8 = 0x11;
const TCP_V6: u8 = 0x21;

async fn connect_tcp(addr: SocketAddr) -> io::Result<TcpStream> {
    let mut tcp = TcpStream::connect(addr).await?;
    hangar_core::net::nodelay(&mut tcp);
    Ok(tcp)
}

pub trait LocalIo: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> LocalIo for T {}

/// Onde o visitante é entregue; os testes trocam o Caddy por memória ou por um servidor próprio.
#[derive(Clone)]
pub struct LocalDialer(Arc<dyn Fn() -> BoxFuture<'static, io::Result<Box<dyn LocalIo>>> + Send + Sync>);

impl LocalDialer {
    /// O Caddy desta máquina, que atende todos os hosts publicados.
    pub fn caddy() -> Self {
        Self::tcp(SocketAddr::from((Ipv4Addr::LOCALHOST, CADDY_HTTPS_PORT)))
    }

    pub fn tcp(addr: SocketAddr) -> Self {
        Self::custom(move || connect_tcp(addr))
    }

    pub fn custom<F, Fut, T>(dial: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = io::Result<T>> + Send + 'static,
        T: LocalIo + 'static,
    {
        Self(Arc::new(move || {
            let dialing = dial();
            Box::pin(async move { Ok(Box::new(dialing.await?) as Box<dyn LocalIo>) })
        }))
    }

    async fn dial(&self) -> io::Result<Box<dyn LocalIo>> {
        (self.0)().await
    }
}

/// Atende cada pedido do `frps` numa tarefa própria. As conexões em curso caem junto com o túnel:
/// o canal só fecha quando a sessão de controle termina de vez.
pub(super) async fn serve(
    mut requests: mpsc::UnboundedReceiver<WorkRequest>,
    sites: watch::Receiver<Vec<Site>>,
    local: LocalDialer,
) {
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                Some(request) => {
                    conns.spawn(work(request, sites.clone(), local.clone()));
                }
                None => return,
            },
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
}

/// A queda da sessão encerra a conexão inteira: a cópia presa escrevendo no Caddy não veria o fim
/// do stream.
async fn work(request: WorkRequest, sites: watch::Receiver<Vec<Site>>, local: LocalDialer) {
    let opener = request.opener.clone();
    tokio::select! {
        () = relay(request, sites, local) => {}
        _ = opener.closed() => {}
    }
}

/// Como o `frpc`: sem prazo até o StartWorkConn, que só chega quando aparece um visitante; o stream
/// fica de reserva no `frps` até lá e morre com a sessão.
async fn relay(request: WorkRequest, sites: watch::Receiver<Vec<Site>>, local: LocalDialer) {
    let mut stream = match request.opener.open().await {
        Ok(stream) => stream,
        Err(e) => return tracing::warn!(error = %e, "conexão de trabalho do túnel não abriu"),
    };
    let hello = Msg::NewWorkConn(NewWorkConn { run_id: request.run_id, ..NewWorkConn::default() });
    if let Err(e) = send(&mut stream, &hello).await {
        return tracing::debug!(error = %e, "conexão de trabalho do túnel caiu antes do NewWorkConn");
    }
    let mut decoder = Decoder::new(stream);
    let start = match decoder.next().await {
        Ok(Some(Msg::StartWorkConn(start))) => start,
        Ok(Some(_)) => return tracing::warn!("conexão de trabalho do túnel recebeu outra mensagem no lugar do StartWorkConn"),
        Ok(None) => return,
        Err(e) => return tracing::debug!(error = %e, "conexão de trabalho do túnel caiu antes do StartWorkConn"),
    };
    let mut stream = decoder.into_inner();
    if !start.error.is_empty() {
        tracing::warn!(error = %start.error, "o frps recusou a conexão de trabalho");
        return close(&mut stream).await;
    }
    // Proxy que já saiu (CloseProxy cruzou com o visitante): o `frpc` também só fecha.
    if !sites.borrow().iter().any(|site| site.host == start.proxy_name) {
        tracing::debug!(proxy = %start.proxy_name, "conexão de trabalho para proxy que não é mais deste cliente");
        return close(&mut stream).await;
    }
    let header = match proxy_header(&start) {
        Ok(header) => header,
        Err(e) => {
            tracing::warn!(error = %e, "conexão de trabalho do túnel sem endereço válido do visitante");
            return close(&mut stream).await;
        }
    };
    let mut local = match timeout(LOCAL_TIMEOUT, local.dial()).await {
        Ok(Ok(local)) => local,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "o Caddy local não aceitou a conexão do visitante");
            return close(&mut stream).await;
        }
        Err(_) => {
            tracing::warn!("o Caddy local não atendeu a conexão do visitante em 10 s");
            return close(&mut stream).await;
        }
    };
    if let Some(header) = header {
        if let Err(e) = local.write_all(&header).await {
            tracing::warn!(error = %e, "o Caddy local fechou antes do cabeçalho PROXY");
            let _ = local.shutdown().await;
            return close(&mut stream).await;
        }
    }
    join(stream, local).await;
}

/// Sem prazo: quem precisa de um é o canal de controle, que tem o próprio `send`.
pub(super) async fn send<W: AsyncWrite + Unpin>(writer: &mut W, msg: &Msg) -> io::Result<()> {
    writer.write_all(&codec::encode(msg)).await?;
    writer.flush().await
}

/// FIN antes de soltar: o yamux solto aberto manda RST, e o do Go descarta o que o `frps` ainda não
/// leu do stream.
async fn close(stream: &mut MuxStream) {
    let _ = stream.shutdown().await;
}

/// Como o `Join` do frp: quando um sentido acaba, os dois lados fecham.
async fn join(work: MuxStream, local: Box<dyn LocalIo>) {
    let (mut work_read, mut work_write) = tokio::io::split(work);
    let (mut local_read, mut local_write) = tokio::io::split(local);
    tokio::select! {
        _ = copy(&mut work_read, &mut local_write) => {}
        _ = copy(&mut local_read, &mut work_write) => {}
    }
    let _ = tokio::join!(work_write.shutdown(), local_write.shutdown());
}

async fn copy<R, W>(from: &mut R, to: &mut W) -> io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    tokio::io::copy_buf(&mut BufReader::with_capacity(COPY_BUFFER, from), to).await
}

/// Cabeçalho PROXY v2 com o visitante, como o `go-proxyproto` do `frpc` monta: sem TLV, IPv4 só
/// quando as duas pontas são IPv4. `None` quando o `frps` não manda a origem.
fn proxy_header(start: &StartWorkConn) -> Result<Option<Vec<u8>>, String> {
    if start.src_addr.is_empty() || start.src_port == 0 {
        return Ok(None);
    }
    let dst_addr = if start.dst_addr.is_empty() { "127.0.0.1" } else { start.dst_addr.as_str() };
    let (src, dst) = (parse_ip(&start.src_addr)?, parse_ip(dst_addr)?);
    let mut out = Vec::with_capacity(SIGNATURE.len() + 4 + 36);
    out.extend_from_slice(&SIGNATURE);
    out.push(VERSION_PROXY);
    match (src, dst) {
        (IpAddr::V4(src), IpAddr::V4(dst)) => {
            out.push(TCP_V4);
            out.extend_from_slice(&12u16.to_be_bytes());
            out.extend_from_slice(&src.octets());
            out.extend_from_slice(&dst.octets());
        }
        (src, dst) => {
            out.push(TCP_V6);
            out.extend_from_slice(&36u16.to_be_bytes());
            out.extend_from_slice(&as_v6(src).octets());
            out.extend_from_slice(&as_v6(dst).octets());
        }
    }
    out.extend_from_slice(&start.src_port.to_be_bytes());
    out.extend_from_slice(&start.dst_port.to_be_bytes());
    Ok(Some(out))
}

/// IPv4 mapeado em IPv6 conta como IPv4, como o `To4()` do Go.
fn parse_ip(text: &str) -> Result<IpAddr, String> {
    text.parse::<IpAddr>().map(|ip| ip.to_canonical()).map_err(|_| format!("endereço inválido: {text}"))
}

fn as_v6(ip: IpAddr) -> Ipv6Addr {
    match ip {
        IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        IpAddr::V6(ip) => ip,
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn caddy_connection_has_nodelay() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let tcp = connect_tcp(listener.local_addr().unwrap()).await.unwrap();
        assert!(tcp.nodelay().unwrap(), "o Nagle segura o pedaço seguinte até o ACK atrasado do Caddy");
    }

    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
    use tokio::sync::{mpsc, watch};
    use tokio::time::{timeout, Instant};

    use super::super::transport::Mux;
    use super::*;

    const HOST: &str = "pc.conta.hangar.dev.br";
    /// Teto: bem acima de qualquer espera do código, só estoura se travar.
    const CEILING: Duration = Duration::from_secs(300);

    fn start(proxy_name: &str, src: (&str, u16), dst: (&str, u16)) -> StartWorkConn {
        StartWorkConn {
            proxy_name: proxy_name.to_owned(),
            src_addr: src.0.to_owned(),
            src_port: src.1,
            dst_addr: dst.0.to_owned(),
            dst_port: dst.1,
            error: String::new(),
        }
    }

    #[test]
    fn ipv4_header_with_literal_bytes() {
        let header = proxy_header(&start(HOST, ("1.2.3.4", 5678), ("10.0.0.1", 443))).unwrap().unwrap();
        let want: Vec<u8> = vec![
            0x0D, 0x0A, 0x0D, 0x0A, 0x00, 0x0D, 0x0A, 0x51, 0x55, 0x49, 0x54, 0x0A, // assinatura
            0x21, // versão 2, PROXY
            0x11, // TCP sobre IPv4
            0x00, 0x0C, // 12 bytes de endereço
            1, 2, 3, 4, // origem
            10, 0, 0, 1, // destino
            0x16, 0x2E, // 5678
            0x01, 0xBB, // 443
        ];
        assert_eq!(header, want);
    }

    #[test]
    fn ipv6_header_with_literal_bytes() {
        let header = proxy_header(&start(HOST, ("2001:db8::1", 5678), ("2001:db8::2", 443))).unwrap().unwrap();
        let mut want: Vec<u8> = vec![
            0x0D, 0x0A, 0x0D, 0x0A, 0x00, 0x0D, 0x0A, 0x51, 0x55, 0x49, 0x54, 0x0A, 0x21,
            0x21, // TCP sobre IPv6
            0x00, 0x24, // 36 bytes de endereço
        ];
        want.extend_from_slice(&[0x20, 0x01, 0x0D, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01]);
        want.extend_from_slice(&[0x20, 0x01, 0x0D, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x02]);
        want.extend_from_slice(&[0x16, 0x2E, 0x01, 0xBB]);
        assert_eq!(header, want);
    }

    #[test]
    fn ipv4_source_and_ipv6_destination_become_ipv4_mapped_ipv6() {
        let header = proxy_header(&start(HOST, ("1.2.3.4", 5678), ("2001:db8::2", 443))).unwrap().unwrap();
        assert_eq!(&header[13..16], &[0x21, 0x00, 0x24]);
        assert_eq!(&header[16..32], &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 1, 2, 3, 4]);
    }

    #[test]
    fn empty_destination_means_127_0_0_1() {
        let header = proxy_header(&start(HOST, ("1.2.3.4", 5678), ("", 443))).unwrap().unwrap();
        assert_eq!(&header[13..16], &[0x11, 0x00, 0x0C]);
        assert_eq!(&header[20..24], &[127, 0, 0, 1]);
    }

    #[test]
    fn no_header_without_source_or_port() {
        assert_eq!(proxy_header(&start(HOST, ("", 5678), ("10.0.0.1", 443))).unwrap(), None);
        assert_eq!(proxy_header(&start(HOST, ("1.2.3.4", 0), ("10.0.0.1", 443))).unwrap(), None);
    }

    /// Lado do `frps`: a sessão yamux em memória, o pedido já entregue ao `serve` e o destino local
    /// trocado por pares duplex que chegam ao teste a cada conexão.
    struct Rig {
        _client: Mux,
        _server: Mux,
        inbound: mpsc::UnboundedReceiver<MuxStream>,
        locals: mpsc::UnboundedReceiver<DuplexStream>,
        requests: mpsc::UnboundedSender<WorkRequest>,
        _sites: watch::Sender<Vec<Site>>,
    }

    fn rig(local: Option<LocalDialer>) -> Rig {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let client = Mux::client(a);
        let (server, inbound) = Mux::server(b);
        let (locals_tx, locals) = mpsc::unbounded_channel();
        let local = local.unwrap_or_else(|| {
            LocalDialer::custom(move || {
                let (near, far) = tokio::io::duplex(64 * 1024);
                let sent = locals_tx.send(far);
                async move {
                    sent.map_err(|_| io::Error::other("o teste acabou"))?;
                    Ok(near)
                }
            })
        });
        let (sites_tx, sites) = watch::channel(vec![Site { host: HOST.to_owned() }]);
        let (requests, requests_rx) = mpsc::unbounded_channel();
        tokio::spawn(serve(requests_rx, sites, local));
        let request = WorkRequest { opener: client.opener(), run_id: "run-1".to_owned() };
        requests.send(request).unwrap();
        Rig { _client: client, _server: server, inbound, locals, requests, _sites: sites_tx }
    }

    /// Recebe o stream de trabalho, confere o NewWorkConn em claro e responde o StartWorkConn.
    async fn accept(rig: &mut Rig, start: StartWorkConn) -> MuxStream {
        let stream = timeout(CEILING, rig.inbound.recv()).await.expect("o cliente não abriu o stream").unwrap();
        let mut decoder = Decoder::new(stream);
        let first = timeout(CEILING, decoder.next()).await.unwrap().unwrap();
        assert_eq!(first, Some(Msg::NewWorkConn(NewWorkConn { run_id: "run-1".to_owned(), ..Default::default() })));
        let mut stream = decoder.into_inner();
        stream.write_all(&codec::encode(&Msg::StartWorkConn(start))).await.unwrap();
        stream.flush().await.unwrap();
        stream
    }

    /// Lê até o fim, que chega por FIN ou por RST.
    async fn read_until_closed<R: AsyncRead + Unpin>(io: &mut R) -> Vec<u8> {
        let mut got = Vec::new();
        let _ = timeout(CEILING, io.read_to_end(&mut got)).await.expect("o lado não fechou");
        got
    }

    async fn read_exact_n<R: AsyncRead + Unpin>(io: &mut R, n: usize) -> Vec<u8> {
        let mut got = vec![0u8; n];
        timeout(CEILING, io.read_exact(&mut got)).await.expect("os bytes não chegaram").unwrap();
        got
    }

    #[tokio::test(start_paused = true)]
    async fn start_work_conn_with_error_closes_without_dialing_local() {
        let mut rig = rig(None);
        let mut refused = start(HOST, ("1.2.3.4", 5678), ("10.0.0.1", 443));
        refused.error = "proxy fechado".to_owned();
        let mut stream = accept(&mut rig, refused).await;
        assert_eq!(read_until_closed(&mut stream).await, b"");
        assert!(rig.locals.try_recv().is_err(), "ligou no destino local mesmo com o erro");
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_proxy_closes_without_dialing_local() {
        let mut rig = rig(None);
        let mut stream = accept(&mut rig, start("outro.conta.hangar.dev.br", ("", 0), ("", 0))).await;
        assert_eq!(read_until_closed(&mut stream).await, b"");
        assert!(rig.locals.try_recv().is_err(), "ligou no destino local para um proxy que não é deste cliente");
    }

    #[tokio::test(start_paused = true)]
    async fn empty_source_copies_without_header_and_closes_both_sides() {
        let mut rig = rig(None);
        let mut stream = accept(&mut rig, start(HOST, ("", 0), ("", 0))).await;
        stream.write_all(b"hello").await.unwrap();
        stream.flush().await.unwrap();
        let mut local = timeout(CEILING, rig.locals.recv()).await.unwrap().unwrap();
        assert_eq!(read_exact_n(&mut local, 5).await, b"hello");
        local.write_all(b"world").await.unwrap();
        assert_eq!(read_exact_n(&mut stream, 5).await, b"world");
        // O visitante acabou: o local também é fechado, e o stream de trabalho termina.
        stream.shutdown().await.unwrap();
        assert_eq!(read_until_closed(&mut local).await, b"");
        assert_eq!(read_until_closed(&mut stream).await, b"");
    }

    #[tokio::test(start_paused = true)]
    async fn with_source_the_header_goes_before_the_data() {
        let mut rig = rig(None);
        let mut stream = accept(&mut rig, start(HOST, ("1.2.3.4", 5678), ("10.0.0.1", 443))).await;
        stream.write_all(b"hello").await.unwrap();
        stream.flush().await.unwrap();
        let mut local = timeout(CEILING, rig.locals.recv()).await.unwrap().unwrap();
        let header = proxy_header(&start(HOST, ("1.2.3.4", 5678), ("10.0.0.1", 443))).unwrap().unwrap();
        let got = read_exact_n(&mut local, header.len() + 5).await;
        assert_eq!(&got[..12], &SIGNATURE);
        assert_eq!(&got[16..20], &[1, 2, 3, 4]);
        assert_eq!(&got[header.len()..], b"hello");
        // O Caddy fechou: a resposta inteira chega ao visitante antes do fim do stream.
        local.write_all(b"resposta").await.unwrap();
        drop(local);
        assert_eq!(read_until_closed(&mut stream).await, b"resposta");
    }

    #[tokio::test(start_paused = true)]
    async fn local_not_answering_in_10_s_closes_the_stream() {
        let never = LocalDialer::custom(|| std::future::pending::<io::Result<DuplexStream>>());
        let mut rig = rig(Some(never));
        let mut stream = accept(&mut rig, start(HOST, ("", 0), ("", 0))).await;
        let asked = Instant::now();
        assert_eq!(read_until_closed(&mut stream).await, b"");
        let waited = asked.elapsed();
        assert!(waited >= Duration::from_secs(10) && waited < Duration::from_secs(11), "{waited:?}");
    }

    /// Destino local que avisa quando é solto, sem que o teste precise ler dele.
    struct Tracked {
        io: DuplexStream,
        _alive: tokio::sync::oneshot::Sender<()>,
    }

    impl AsyncRead for Tracked {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<io::Result<()>> {
            std::pin::Pin::new(&mut self.io).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for Tracked {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<io::Result<usize>> {
            std::pin::Pin::new(&mut self.io).poll_write(cx, buf)
        }

        fn poll_flush(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
            std::pin::Pin::new(&mut self.io).poll_flush(cx)
        }

        fn poll_shutdown(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
            std::pin::Pin::new(&mut self.io).poll_shutdown(cx)
        }
    }

    /// Cópia presa escrevendo num Caddy que não lê, com a leitura local parada: a queda da sessão
    /// ainda solta a conexão local.
    #[tokio::test(start_paused = true)]
    async fn session_end_releases_a_copy_stuck_writing_to_local() {
        let (far_tx, mut far_rx) = mpsc::unbounded_channel();
        let stuck = LocalDialer::custom(move || {
            let (near, far) = tokio::io::duplex(16);
            let (alive_tx, alive) = tokio::sync::oneshot::channel();
            let sent = far_tx.send((far, alive));
            let tracked = Tracked { io: near, _alive: alive_tx };
            async move {
                sent.map_err(|_| io::Error::other("o teste acabou"))?;
                Ok(tracked)
            }
        });
        let mut rig = rig(Some(stuck));
        let mut stream = accept(&mut rig, start(HOST, ("", 0), ("", 0))).await;
        stream.write_all(&[7u8; 64 * 1024]).await.unwrap();
        stream.flush().await.unwrap();
        let (_far, alive) = timeout(CEILING, far_rx.recv()).await.unwrap().unwrap();
        // Relógio parado: a espera só deixa as tarefas chegarem ao ponto em que travam.
        tokio::time::sleep(Duration::from_secs(1)).await;

        drop(rig._client);
        let released = timeout(CEILING, alive).await.expect("a conexão local ficou presa depois da queda da sessão");
        assert!(released.is_err(), "a conexão local ainda está viva");
    }

    #[tokio::test(start_paused = true)]
    async fn end_of_request_channel_drops_ongoing_connections() {
        let mut rig = rig(None);
        let mut stream = accept(&mut rig, start(HOST, ("", 0), ("", 0))).await;
        stream.write_all(b"x").await.unwrap();
        stream.flush().await.unwrap();
        let mut local = timeout(CEILING, rig.locals.recv()).await.unwrap().unwrap();
        assert_eq!(read_exact_n(&mut local, 1).await, b"x");
        drop(rig.requests);
        assert_eq!(read_until_closed(&mut local).await, b"");
    }
}
