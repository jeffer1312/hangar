use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Cliente TLS com o verificador do sistema; sem ALPN. Com `extra_root` (só teste), ela é a única raiz aceita.
pub fn platform_tls(extra_root: Option<rustls::pki_types::CertificateDer<'static>>) -> Result<rustls::ClientConfig, rustls::Error> {
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let verifier: Arc<dyn rustls::client::danger::ServerCertVerifier> = match extra_root {
        // Pelo webpki o resultado é o mesmo em todo sistema: o verificador do Windows recusa a raiz de teste.
        Some(root) => {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(root)?;
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()
                .map_err(|error| rustls::Error::General(error.to_string()))?
        }
        None => Arc::new(rustls_platform_verifier::Verifier::new(provider.clone())?),
    };
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth())
}

/// Configuração TLS compartilhada por todo `http_client()` do processo: carrega as raízes do sistema
/// (ou o verificador nativo no Windows/macOS) uma única vez, sem reler `/etc/ssl/certs` a cada build.
fn shared_tls() -> Option<rustls::ClientConfig> {
    static TLS: OnceLock<Option<rustls::ClientConfig>> = OnceLock::new();
    TLS.get_or_init(|| match platform_tls(None) {
        Ok(mut config) => {
            // `reqwest` só preenche ALPN sozinho no caminho `TlsBackend::Rustls`, não no pré-configurado.
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Some(config)
        }
        Err(error) => {
            tracing::warn!(%error, "TLS compartilhado não inicializou; usando o padrão do reqwest");
            None
        }
    })
    .clone()
}

/// Todo cliente HTTP do servidor nasce aqui. Uma dependência liga `gzip`, `http2` e (no Windows)
/// `native-tls` no reqwest, e o Cargo estende isso a todo cliente: sem estes desligamentos ele
/// passaria a descomprimir sozinho, negociar HTTP/2 e usar o TLS do sistema.
pub fn http_client() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder().no_gzip().http1_only();
    match shared_tls() {
        Some(tls) => builder.tls_backend_preconfigured(tls),
        None => builder.tls_backend_rustls(),
    }
}

/// O outro lado atendeu, mas não tem certificado válido para o nome. O Caddy sem certificado recusa com
/// `internal_error`; o `frps` sem túnel para o nome recusa com `unrecognized_name`, que é máquina desligada.
pub fn lacks_certificate(error: &(dyn std::error::Error + 'static)) -> bool {
    if let Some(tls) = error.downcast_ref::<rustls::Error>() {
        return matches!(tls, rustls::Error::AlertReceived(rustls::AlertDescription::InternalError) | rustls::Error::InvalidCertificate(_));
    }
    // O `source` de um `io::Error` pula o erro que ele embrulha.
    let wrapped = error.downcast_ref::<std::io::Error>().and_then(std::io::Error::get_ref)
        .map(|inner| inner as &(dyn std::error::Error + 'static));
    wrapped.or_else(|| error.source()).is_some_and(lacks_certificate)
}

/// Todo socket TCP do servidor, aceito ou aberto. Sem isso o Nagle segura o último pedaço de uma
/// resposta em pedaços até o ACK atrasado do outro lado; o asyncio do Python já liga sozinho.
pub fn nodelay(tcp: &mut tokio::net::TcpStream) {
    if let Err(e) = tcp.set_nodelay(true) {
        tracing::warn!("TCP_NODELAY não ligou: {e}");
    }
}

/// Tamanho máximo do quadro do runtime e do texto de um lote.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// Código de quem recusa abrir prévia de porta que não é página (Postgres, Redis).
pub const PORT_NOT_HTTP: &str = "port_not_http";

/// `127.0.0.1` primeiro; sem nada ali, o `[::1]` (servidor que só escuta em IPv6).
pub async fn connect_loopback(port: u16) -> std::io::Result<tokio::net::TcpStream> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    connect_first(&[IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V6(Ipv6Addr::LOCALHOST)], port).await
}

/// Cada endereço na ordem, até um aceitar. O erro que volta segue `loopback_error`.
pub async fn connect_first(ips: &[std::net::IpAddr], port: u16) -> std::io::Result<tokio::net::TcpStream> {
    let mut failed: Option<std::io::Error> = None;
    for ip in ips {
        match tokio::net::TcpStream::connect((*ip, port)).await {
            Ok(tcp) => return Ok(tcp),
            Err(e) => failed = Some(match failed { Some(before) => loopback_error(before, e), None => e }),
        }
    }
    Err(failed.unwrap_or_else(|| std::io::ErrorKind::InvalidInput.into()))
}

/// Sem IPv6 na máquina o `[::1]` falha por outro motivo; aí a recusa do IPv4 é a que diz "nada escuta ali".
fn loopback_error(v4: std::io::Error, v6: std::io::Error) -> std::io::Error {
    use std::io::ErrorKind::ConnectionRefused;
    if v4.kind() == ConnectionRefused && v6.kind() != ConnectionRefused { v4 } else { v6 }
}

/// A porta do loopback respondeu e a resposta não é HTTP. Sem isso, a prévia de um Postgres mostra o
/// 502 cru do proxy. Silêncio dentro do prazo não decide: o `next dev` compila a página no primeiro pedido.
pub async fn answers_not_http(port: u16) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let probe = async {
        let mut tcp = connect_loopback(port).await.ok()?;
        tcp.write_all(b"HEAD / HTTP/1.0\r\nHost: localhost\r\n\r\n").await.ok()?;
        let mut head = [0u8; 5];
        // Fechar sem responder também é resposta: servidor HTTP sempre manda a linha de status.
        Some(tcp.read_exact(&mut head).await.is_err() || &head != b"HTTP/")
    };
    tokio::time::timeout(Duration::from_secs(3), probe).await.ok().flatten().unwrap_or(false)
}

pub struct AbortOnDrop(pub tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) { self.0.abort(); }
}

pub fn local_url(url: &str) -> bool {
    reqwest::Url::parse(url.trim())
        .is_ok_and(|url| url.host_str().is_some_and(local_host))
}

/// Endereço que só existe nesta máquina ou na rede privada dela.
pub fn local_host(host: &str) -> bool {
    match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            let [a, b, c, d] = ip.octets();
            if a == 192 && b == 0 && c == 0 && matches!(d, 9 | 10) {
                return false;
            }
            // A definição Python inclui endereços especiais sem alcance global.
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || a == 0
                || a >= 240
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113)
        }
        Ok(std::net::IpAddr::V6(ip)) => ip
            .to_ipv4_mapped()
            .map(|ip| local_host(&ip.to_string()))
            .unwrap_or_else(|| {
                let n = u128::from(ip);
                let inside = |network: &str, prefix: u32| {
                    let base = u128::from(network.parse::<std::net::Ipv6Addr>().unwrap());
                    n >> (128 - prefix) == base >> (128 - prefix)
                };
                if [
                    ("2001:1::1", 128),
                    ("2001:1::2", 128),
                    ("2001:3::", 32),
                    ("2001:4:112::", 48),
                    ("2001:20::", 28),
                    ("2001:30::", 28),
                ]
                .iter()
                .any(|(net, p)| inside(net, *p))
                {
                    return false;
                }
                ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_unique_local()
                    || ip.is_unicast_link_local()
                    || [
                        ("64:ff9b:1::", 48),
                        ("100::", 64),
                        ("2001::", 23),
                        ("2001:db8::", 32),
                        ("2002::", 16),
                        ("3fff::", 20),
                    ]
                    .iter()
                    .any(|(net, p)| inside(net, *p))
            }),
        Err(_) => matches!(host, "localhost" | "localhost.localdomain"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};

    #[test]
    fn loopback_error_keeps_the_ipv4_refusal_when_ipv6_is_missing() {
        let pick = |v4, v6| super::loopback_error(Error::from(v4), Error::from(v6)).kind();
        for missing in [ErrorKind::AddrNotAvailable, ErrorKind::NetworkUnreachable, ErrorKind::Unsupported] {
            assert_eq!(pick(ErrorKind::ConnectionRefused, missing), ErrorKind::ConnectionRefused);
        }
        assert_eq!(pick(ErrorKind::ConnectionRefused, ErrorKind::ConnectionRefused), ErrorKind::ConnectionRefused);
        assert_eq!(pick(ErrorKind::TimedOut, ErrorKind::AddrNotAvailable), ErrorKind::AddrNotAvailable);
    }

    #[test]
    fn http_client_builds_with_shared_preconfigured_tls() {
        let tls = super::shared_tls().expect("verificador TLS do sistema disponível");
        assert_eq!(tls.alpn_protocols, vec![b"http/1.1".to_vec()]);
        // Prova que o `reqwest::ClientBuilder::tls_backend_preconfigured` aceitou a versão do `rustls::ClientConfig`.
        let first = super::http_client().build().expect("primeiro cliente HTTP");
        let second = super::http_client().build().expect("segundo cliente HTTP");
        drop((first, second));
    }

    #[tokio::test]
    async fn connect_first_tries_in_order_and_an_empty_list_is_an_error() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        // Nada no [::1] dessa porta (ou máquina sem IPv6): a falha dele não impede o 127.0.0.1 depois.
        let tcp = super::connect_first(&[IpAddr::V6(Ipv6Addr::LOCALHOST), IpAddr::V4(Ipv4Addr::LOCALHOST)], port).await.unwrap();
        assert_eq!(tcp.peer_addr().unwrap().ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(super::connect_first(&[], port).await.unwrap_err().kind(), ErrorKind::InvalidInput);
    }
}
