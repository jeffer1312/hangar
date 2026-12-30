//! As conexões do comando: `CONNECT` ao site da entrada termina aqui, com a senha posta nos cabeçalhos; aos outros, vira túnel.
use std::{convert::Infallible, error::Error, io, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};

use bytes::Bytes;
use futures_util::{StreamExt, stream, stream::BoxStream};
use http_body_util::{BodyDataStream, BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{Request, Response, StatusCode, body::{Body, Frame, Incoming}, header::{self, HeaderMap, HeaderName, HeaderValue}, service::service_fn};
use hyper_util::rt::TokioIo;
use memchr::memmem;
use tokio::{io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader}, net::{TcpListener, TcpStream}, task::JoinSet, time::timeout};

use crate::{Shared, host_name, scrub::{self, Scrubber}};

const MAX_HEAD: u64 = 16 * 1024;
const CONNECT: Duration = Duration::from_secs(15);

type Reply = Response<UnsyncBoxBody<Bytes, reqwest::Error>>;

pub(crate) async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let mut open = JoinSet::new();
    loop {
        tokio::select! {
            conn = listener.accept() => match conn {
                Ok((stream, _)) => { open.spawn(connection(stream, shared.clone())); }
                Err(error) => {
                    // Sem descritor livre: insistir na hora só gira o laço.
                    tracing::warn!(kind = ?error.kind(), "cofre: o proxy não aceitou uma conexão");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
            Some(_) = open.join_next() => {}
        }
    }
}

async fn connection(stream: TcpStream, shared: Arc<Shared>) {
    let mut stream = BufReader::new(stream);
    let target = match timeout(CONNECT, connect_target(&mut stream)).await { Ok(Ok(target)) => target, _ => return };
    let Some((host, port)) = target else {
        let _ = stream.write_all(b"HTTP/1.1 501 Not Implemented\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    if !shared.site.covers(&host, port) { return tunnel(stream, &host, port, &shared).await; }
    let config = match shared.ca.server_config(&host) {
        Ok(config) => config,
        Err(_) => { tracing::warn!("cofre: o proxy não montou o certificado do site"); return; }
    };
    if stream.write_all(ESTABLISHED).await.is_err() { return; }
    let tls = match tokio_rustls::TlsAcceptor::from(config).accept(stream).await {
        Ok(tls) => tls,
        Err(_) => { shared.seen.client_refused.store(true, Ordering::Relaxed); return; }
    };
    let asked = AtomicBool::new(false);
    let service = service_fn(|req| {
        asked.store(true, Ordering::Relaxed);
        let (shared, host) = (shared.clone(), host.clone());
        async move { Ok::<_, Infallible>(forward(req, &host, &shared).await) }
    });
    // Erro aqui é o programa que fechou no meio; o que importa ao comando já foi anotado.
    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), service).await;
    // No TLS 1.3 a recusa do certificado chega depois do aperto de mão, e há programa (o wget) que só fecha a conexão.
    if !asked.load(Ordering::Relaxed) { shared.seen.client_refused.store(true, Ordering::Relaxed); }
}

const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";

/// O alvo do `CONNECT`, com o cabeçalho inteiro lido; `None` para qualquer outro pedido.
async fn connect_target(stream: &mut BufReader<TcpStream>) -> io::Result<Option<(String, u16)>> {
    let mut head = stream.take(MAX_HEAD);
    let mut first = String::new();
    head.read_line(&mut first).await?;
    let mut line = String::new();
    loop {
        line.clear();
        if head.read_line(&mut line).await? == 0 { return Err(io::ErrorKind::UnexpectedEof.into()); }
        if line.trim_end().is_empty() { break; }
    }
    let mut words = first.split_whitespace();
    let (Some("CONNECT"), Some(target)) = (words.next(), words.next()) else { return Ok(None) };
    Ok(target.rsplit_once(':').and_then(|(host, port)| {
        Some((host_name(host)?, port.parse().ok()?))
    }))
}

async fn tunnel(mut stream: BufReader<TcpStream>, host: &str, port: u16, shared: &Shared) {
    shared.seen.others.lock().unwrap_or_else(|e| e.into_inner()).insert(if port == 443 { host.to_owned() } else { format!("{host}:{port}") });
    let Some(mut upstream) = dial(host, port).await else {
        let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    if stream.write_all(ESTABLISHED).await.is_err() { return; }
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
}

/// Um prazo por endereço: IPv6 que não responde não gasta o do IPv4.
async fn dial(host: &str, port: u16) -> Option<TcpStream> {
    for addr in timeout(CONNECT, tokio::net::lookup_host((host, port))).await.ok()?.ok()? {
        if let Ok(Ok(stream)) = timeout(Duration::from_secs(5), TcpStream::connect(addr)).await { return Some(stream); }
    }
    None
}

/// O certificado do site não passou.
fn unverified(error: &(dyn Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(error) = cause {
        if matches!(error.downcast_ref(), Some(rustls::Error::InvalidCertificate(_))) { return true; }
        // O `source` do `io::Error` pula o erro que ele guarda, que pode ser outro `io::Error`.
        let inner = error.downcast_ref::<io::Error>().and_then(io::Error::get_ref).map(|e| e as &(dyn Error + 'static));
        cause = inner.or_else(|| error.source());
    }
    false
}

fn refuse(status: StatusCode, why: &'static str) -> Reply {
    let mut reply = Response::new(Full::new(Bytes::from_static(why.as_bytes())).map_err(|never| match never {}).boxed_unsync());
    *reply.status_mut() = status;
    reply.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    reply
}

/// Os cabeçalhos que valem só entre dois pontos, os que o `Connection` cita e os que este lado refaz.
fn drop_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers.get_all(header::CONNECTION).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(','))
        .filter_map(|name| name.trim().parse().ok()).collect();
    for name in named { headers.remove(name); }
    for name in ["connection", "keep-alive", "proxy-connection", "proxy-authorization", "proxy-authenticate", "te", "trailer", "transfer-encoding", "upgrade", "expect"] {
        headers.remove(name);
    }
}

fn same_host(headers: &HeaderMap, host: &str) -> bool {
    let Some(sent) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    let name = match sent.strip_prefix('[') { Some(v6) => v6.split(']').next().unwrap_or(""), None => sent.split(':').next().unwrap_or("") };
    name.trim_end_matches('.').eq_ignore_ascii_case(host)
}

async fn forward(req: Request<Incoming>, host: &str, shared: &Arc<Shared>) -> Reply {
    let (mut parts, body) = req.into_parts();
    let seen = &shared.seen;
    let placeholder = shared.placeholder.as_bytes();
    // O certificado conferido é o de `host`: um `Host` diferente levaria a senha a outro dono atrás do mesmo servidor.
    if !same_host(&parts.headers, host) { return refuse(StatusCode::MISDIRECTED_REQUEST, "hangar: o Host do pedido não é o site da conexão"); }
    let Some(path) = parts.uri.path_and_query().map(|p| p.as_str().to_owned()).filter(|p| p.starts_with('/')) else {
        return refuse(StatusCode::BAD_REQUEST, "hangar: endereço de pedido inválido");
    };
    if memmem::find(path.as_bytes(), placeholder).is_some() {
        seen.in_url.store(true, Ordering::Relaxed);
        return refuse(StatusCode::BAD_REQUEST, "hangar: a senha do cofre só entra em cabeçalho, e este pedido a leva no endereço");
    }
    if parts.headers.contains_key(header::UPGRADE) {
        seen.upgrade.store(true, Ordering::Relaxed);
        return refuse(StatusCode::NOT_IMPLEMENTED, "hangar: o proxy do cofre não atende WebSocket");
    }
    let authority = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
    // Conferido no endereço já montado, que é o que o cliente usa: a senha não sai para um host que não seja o da conexão.
    let target = reqwest::Url::parse(&format!("https://{authority}:{}{path}", shared.site.port)).ok()
        .filter(|url| url.host_str() == Some(authority.as_str()) && url.port_or_known_default() == Some(shared.site.port) && url.username().is_empty());
    let Some(target) = target else { return refuse(StatusCode::BAD_REQUEST, "hangar: endereço de pedido inválido") };
    drop_hop(&mut parts.headers);
    parts.headers.remove(header::HOST);
    let mut injected = false;
    for (name, value) in &mut parts.headers {
        let Some(real) = scrub::inject(name.as_str(), value.as_bytes(), &shared.placeholder, &shared.secret) else { continue };
        let Ok(mut real) = HeaderValue::from_bytes(&real) else { return refuse(StatusCode::BAD_REQUEST, "hangar: a senha não cabe num cabeçalho") };
        real.set_sensitive(true);
        *value = real;
        injected = true;
    }
    // Resposta comprimida não dá para limpar.
    if injected { parts.headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity")); }

    let mut out = shared.upstream.request(parts.method, target).headers(parts.headers);
    if !body.is_end_stream() {
        let watch = shared.clone();
        out = out.body(reqwest::Body::wrap_stream(BodyDataStream::new(body).inspect(move |chunk| {
            if chunk.as_ref().is_ok_and(|c| memmem::find(c, watch.placeholder.as_bytes()).is_some()) { watch.seen.in_body.store(true, Ordering::Relaxed); }
        })));
    }
    let answer = match out.send().await {
        Ok(answer) => answer,
        Err(error) => {
            if unverified(&error) {
                seen.site_unverified.store(true, Ordering::Relaxed);
                return refuse(StatusCode::BAD_GATEWAY, "hangar: o certificado do site não passou na conferência, e a senha não foi enviada");
            }
            seen.site_down.store(true, Ordering::Relaxed);
            return refuse(StatusCode::BAD_GATEWAY, "hangar: o site não respondeu ao proxy do cofre");
        }
    };
    if injected { seen.injected.fetch_add(1, Ordering::Relaxed); } else { seen.without.store(true, Ordering::Relaxed); }
    back(answer, shared)
}

/// Senha mais curta que isto aparece em texto comum: tirá-la da resposta estragaria os dados (`admin` num JSON).
const MIN_SCRUB: usize = 8;

/// `identity` é texto puro, escrito por extenso.
fn encoded(headers: &HeaderMap) -> bool {
    headers.get_all(header::CONTENT_ENCODING).iter().any(|v| !v.as_bytes().trim_ascii().eq_ignore_ascii_case(b"identity"))
}

/// A resposta do site sem a senha, se ele a devolveu.
fn back(answer: reqwest::Response, shared: &Shared) -> Reply {
    let (status, mut headers) = (answer.status(), answer.headers().clone());
    drop_hop(&mut headers);
    let scrub = shared.secret.len() >= MIN_SCRUB;
    for value in headers.values_mut().filter(|_| scrub) {
        if let Some(clean) = scrub::replace(value.as_bytes(), shared.secret.as_bytes(), shared.placeholder.as_bytes()) {
            *value = HeaderValue::from_bytes(&clean).unwrap_or_else(|_| HeaderValue::from_static(""));
        }
    }
    let chunks: BoxStream<'static, Result<Bytes, reqwest::Error>> = if !scrub || encoded(&headers) {
        answer.bytes_stream().boxed()
    } else {
        if shared.secret.len() != shared.placeholder.len() { headers.remove(header::CONTENT_LENGTH); }
        let scrubber = Scrubber::new(&shared.secret, &shared.placeholder);
        stream::unfold(Some((answer.bytes_stream().boxed(), scrubber)), |state| async move {
            let (mut chunks, mut scrubber) = state?;
            match chunks.next().await {
                Some(Ok(chunk)) => { let clean = scrubber.push(&chunk); Some((Ok(clean), Some((chunks, scrubber)))) }
                Some(Err(error)) => Some((Err(error), None)),
                None => Some((Ok(scrubber.finish()), None)),
            }
        }).filter(|chunk| std::future::ready(!chunk.as_ref().is_ok_and(Bytes::is_empty))).boxed()
    };
    let mut reply = Response::new(StreamBody::new(chunks.map(|chunk| chunk.map(Frame::data))).boxed_unsync());
    *reply.status_mut() = status;
    *reply.headers_mut() = headers;
    reply
}
