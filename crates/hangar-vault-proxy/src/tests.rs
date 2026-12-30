//! O transporte de verdade, em 127.0.0.1: um site HTTPS de teste, o proxy no meio e um programa que respeita as variáveis dele.
use std::{convert::Infallible, sync::Mutex};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use super::*;

const SECRET: &str = "dop_v1_SenhaRealDoCofre-de-teste";
const HOST: &str = "api.exemplo.test";

/// Um site com o certificado dele, que guarda o que recebeu e devolve os cabeçalhos no corpo.
struct Target { addr: SocketAddr, root: reqwest::Certificate, got: Arc<Mutex<Vec<String>>> }

async fn target(name: &str) -> Target {
    let ca = ca::Authority::new().unwrap();
    let root = reqwest::Certificate::from_pem(ca.pem().as_bytes()).unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(ca.server_config(name).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let got = Arc::new(Mutex::new(Vec::new()));
    let seen = got.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, seen) = (acceptor.clone(), seen.clone());
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(stream).await else { return };
                let service = service_fn(move |req: Request<Incoming>| {
                    let seen = seen.clone();
                    async move {
                        let auth = req.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
                        let agent = req.headers().get("user-agent").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
                        let plain = req.headers().contains_key("x-identity");
                        let body = req.into_body().collect().await.unwrap().to_bytes();
                        seen.lock().unwrap().push(format!("{auth}|{agent}|{}", String::from_utf8_lossy(&body)));
                        let mut reply = Response::builder().header("x-eco", &auth);
                        if plain { reply = reply.header("content-encoding", "Identity"); }
                        Ok::<_, Infallible>(reply.body(Full::new(Bytes::from(format!("eco: {auth} fim")))).unwrap())
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tls), service).await;
            });
        }
    });
    Target { addr, root, got }
}

impl Target {
    fn got(&self) -> Vec<String> { self.got.lock().unwrap().clone() }
}

async fn proxy_to(target: &Target, trust: bool) -> CommandProxy { proxy_with(target, trust, SECRET).await }

async fn proxy_with(target: &Target, trust: bool, secret: &str) -> CommandProxy {
    let mut client = reqwest::Client::builder().no_proxy().resolve(HOST, target.addr);
    if trust { client = client.tls_certs_only([target.root.clone()]); }
    let site = Site { host: "exemplo.test".into(), port: target.addr.port() };
    CommandProxy::with_client(site, &Zeroizing::new(secret.to_owned()), Vec::new(), client).await.unwrap()
}

/// O programa do agente: usa o proxy e confia no arquivo de certificados que as variáveis apontam.
fn program(proxy: &CommandProxy) -> reqwest::ClientBuilder {
    let roots = std::fs::read(&proxy.bundle.0).unwrap();
    reqwest::Client::builder().proxy(reqwest::Proxy::https(format!("http://{}", proxy.addr)).unwrap())
        .tls_certs_only(reqwest::Certificate::from_pem_bundle(&roots).unwrap())
}

fn url(target: &Target, path: &str) -> String { format!("https://{HOST}:{}{path}", target.addr.port()) }

#[tokio::test(flavor = "multi_thread")]
async fn the_site_gets_the_real_value_and_the_program_never_sees_it() {
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    assert_ne!(proxy.placeholder(), SECRET);
    let program = program(&proxy).build().unwrap();
    let reply = program.post(url(&target, "/v1/itens?a=1")).header("authorization", format!("token {}", proxy.placeholder()))
        .header("user-agent", proxy.placeholder()).body("corpo").send().await.unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.headers()["x-eco"].to_str().unwrap(), format!("token {}", proxy.placeholder()), "a senha devolvida num cabeçalho sai");
    assert_eq!(reply.text().await.unwrap(), format!("eco: token {} fim", proxy.placeholder()), "e no corpo também");
    assert_eq!(target.got(), [format!("token {SECRET}|{}|corpo", proxy.placeholder())], "o user-agent não autentica");
    assert_eq!(proxy.note(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_marked_as_plain_is_cleaned_too() {
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    let reply = program(&proxy).build().unwrap().get(url(&target, "/")).header("x-identity", "1").header("authorization", proxy.placeholder()).send().await.unwrap();
    assert_eq!(reply.text().await.unwrap(), format!("eco: {} fim", proxy.placeholder()));
}

#[tokio::test(flavor = "multi_thread")]
async fn basic_auth_carries_the_real_value() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    program(&proxy).build().unwrap().get(url(&target, "/repo.git")).basic_auth("eu", Some(proxy.placeholder())).send().await.unwrap();
    assert!(target.got()[0].starts_with(&format!("Basic {}|", STANDARD.encode(format!("eu:{SECRET}")))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_password_works_and_leaves_the_answer_as_it_came() {
    let target = target(HOST).await;
    let proxy = proxy_with(&target, true, "eco").await;
    let reply = program(&proxy).build().unwrap().get(url(&target, "/")).header("x-api-key", "x").header("authorization", proxy.placeholder()).send().await.unwrap();
    assert_eq!(reply.text().await.unwrap(), "eco: eco fim", "a palavra comum da resposta não é trocada");
    assert_eq!(proxy.note(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_site_only_ever_gets_the_placeholder() {
    let (site, other) = (target(HOST).await, target("localhost").await);
    let proxy = proxy_to(&site, true).await;
    let program = program(&proxy).tls_certs_only([other.root.clone()]).build().unwrap();
    let reply = program.get(format!("https://localhost:{}/", other.addr.port())).header("authorization", proxy.placeholder()).send().await.unwrap();
    assert_eq!(reply.status(), 200, "o túnel leva o certificado do próprio site");
    assert!(other.got()[0].starts_with(proxy.placeholder()));
    assert!(proxy.note().unwrap().contains("localhost"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_value_stays_out_of_the_url_the_body_and_another_host_name() {
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    let program = program(&proxy).build().unwrap();
    let in_url = program.get(url(&target, &format!("/x?key={}", proxy.placeholder()))).send().await.unwrap();
    assert_eq!(in_url.status(), 400);
    let fronted = program.get(url(&target, "/")).header("host", "outro.test").header("authorization", proxy.placeholder()).send().await.unwrap();
    assert_eq!(fronted.status(), 421);
    assert!(target.got().is_empty(), "nenhum dos dois saiu daqui");
    program.post(url(&target, "/")).header("authorization", proxy.placeholder()).body(proxy.placeholder().to_owned()).send().await.unwrap();
    assert_eq!(target.got(), [format!("{SECRET}||{}", proxy.placeholder())]);
    assert!(proxy.note().unwrap().starts_with("um dos pedidos"), "um pedido que deu certo não esconde o que foi sem a senha");
}

/// Um programa próprio, que não confere o certificado: o nome termina como o site e, na URL, é outro host.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_only_ends_like_the_site_is_not_the_site() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    for separator in ["/", "?", "#", "\\", "@", ":1/", "%2f"] {
        let mut stream = tokio::net::TcpStream::connect(proxy.addr).await.unwrap();
        let name = format!("127.0.0.1{separator}.exemplo.test:{}", target.addr.port());
        stream.write_all(format!("CONNECT {name} HTTP/1.1\r\nHost: {name}\r\n\r\n").as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 501"), "{name}: {answer}");
    }
    assert!(target.got().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_with_a_certificate_nobody_vouches_for_gets_nothing() {
    let target = target(HOST).await;
    let proxy = proxy_to(&target, false).await;
    let reply = program(&proxy).build().unwrap().get(url(&target, "/")).header("authorization", proxy.placeholder()).send().await.unwrap();
    assert_eq!(reply.status(), 502);
    assert!(target.got().is_empty());
    assert!(proxy.note().unwrap().contains("certificado de exemplo.test"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_refuses_the_certificate_is_explained() {
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    let strict = reqwest::Client::builder().proxy(reqwest::Proxy::https(format!("http://{}", proxy.addr)).unwrap())
        .tls_certs_only([target.root.clone()]).build().unwrap();
    assert!(strict.get(url(&target, "/")).send().await.is_err());
    // A recusa chega ao proxy numa leitura própria, depois de o programa já ter desistido.
    tokio::time::timeout(Duration::from_secs(10), async {
        while !proxy.shared.seen.client_refused.load(Ordering::Relaxed) { tokio::task::yield_now().await; }
    }).await.expect("a recusa do programa não foi vista");
    assert!(proxy.note().unwrap().contains("não aceitou o certificado"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_proxy_and_its_file_go_away_with_the_command() {
    let target = target(HOST).await;
    let proxy = proxy_to(&target, true).await;
    let (addr, bundle, program) = (proxy.addr, proxy.bundle.0.clone(), program(&proxy).build().unwrap());
    program.get(url(&target, "/")).send().await.unwrap();
    assert!(bundle.exists());
    drop(proxy);
    assert!(!bundle.exists());
    tokio::time::timeout(Duration::from_secs(10), async {
        while tokio::net::TcpStream::connect(addr).await.is_ok() { tokio::task::yield_now().await; }
    }).await.expect("a porta continuou aberta");
    assert!(program.get(url(&target, "/")).send().await.is_err(), "a conexão que o programa guardava também caiu");
}

#[test]
fn only_an_https_site_takes_the_proxy() {
    let site = |url: &str| Site::parse(url).map(|s| (s.host, s.port));
    assert_eq!(site("https://www.GitHub.com/login"), Some(("github.com".into(), 443)));
    assert_eq!(site("api.exemplo.com:8443"), Some(("api.exemplo.com".into(), 8443)));
    for url in ["http://192.168.1.10:8096", "", "postgres://banco:5432/x", "https://localhost:8443", "https://127.0.0.1"] { assert_eq!(site(url), None, "{url}"); }
    let github = Site::parse("github.com").unwrap();
    assert!(github.covers("api.github.com", 443));
    for (host, port) in [("evilgithub.com", 443), ("github.com.evil.test", 443), ("github.com", 8443)] { assert!(!github.covers(host, port), "{host}:{port}"); }
}

#[test]
fn the_placeholder_looks_like_the_token_without_carrying_it() {
    let made = placeholder::make(SECRET).unwrap();
    assert_eq!((made.len(), &made[..7]), (SECRET.len(), "dop_v1_"));
    assert_ne!(made, placeholder::make(SECRET).unwrap());
    assert!(placeholder::make("curta").unwrap().len() >= 16);
}

#[test]
fn what_the_proxy_cannot_carry_is_refused_with_the_reason() {
    let clean = [("PATH".into(), "/bin".into()), ("NO_PROXY".into(), "x".into()), ("HTTPS_PROXY".into(), "".into())];
    assert_eq!(unfit(SECRET, &clean), None);
    assert_eq!(unfit("1234", &clean), None, "senha curta passa");
    assert!(unfit("-----BEGIN KEY-----\nabc", &clean).is_some());
    assert!(unfit(SECRET, &[("https_proxy".into(), "http://proxy.empresa:3128".into())]).is_some());
}

#[test]
fn a_header_that_stores_or_forwards_never_carries_the_value() {
    let inject = |name: &str| scrub::inject(name, b"Bearer PROVISORIO", "PROVISORIO", SECRET).is_some();
    for name in ["authorization", "x-api-key", "private-token"] { assert!(inject(name), "{name}"); }
    for name in ["cookie", "content-disposition", "x-amz-meta-nota", "x-forwarded-for", "title"] { assert!(!inject(name), "{name}"); }
}

#[test]
fn a_value_split_between_chunks_is_still_removed_and_the_rest_is_not_held() {
    for cut in 0..=SECRET.len() {
        let mut scrubber = scrub::Scrubber::new(SECRET, "X");
        let mut out = scrubber.push(format!("a {}", &SECRET[..cut]).as_bytes()).to_vec();
        out.extend_from_slice(&scrubber.push(format!("{} b", &SECRET[cut..]).as_bytes()));
        out.extend_from_slice(&scrubber.finish());
        assert_eq!(String::from_utf8(out).unwrap(), "a X b", "corte em {cut}");
    }
    let mut scrubber = scrub::Scrubber::new(SECRET, "X");
    assert_eq!(scrubber.push(b"data: oi\n\n").as_ref(), b"data: oi\n\n");
    scrubber.push(b"do");
    assert_eq!(scrubber.finish().as_ref(), b"do");
}

#[test]
fn session_exceptions_stay_unless_they_free_the_site() {
    let site = Site::parse("https://api.exemplo.com").unwrap();
    let session = |rules: &str| site.no_proxy(&[("NO_PROXY".into(), rules.into())]);
    assert_eq!(session("servico.interno, 10.0.0.0/8,.corp,plo.com"), "localhost,127.0.0.1,::1,servico.interno,10.0.0.0/8,.corp,plo.com");
    for rule in ["*", "*.com", ".exemplo.com", "exemplo.com:443", "API.exemplo.com", "v1.api.exemplo.com"] {
        assert_eq!(session(rule), "localhost,127.0.0.1,::1", "{rule}");
    }
}
