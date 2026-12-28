//! "Entrar com Google" e o vínculo do Google a uma conta já aberta: o navegador volta a uma porta deste computador, que
//! atende um retorno só. O segredo do pedido fica aqui, então o código de outro pedido não serve.
use super::*;
use super::accounts::{login_page, read_request_head};
use super::connect;
use super::sign_in::failure_text;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hangar_connect_client::{CONNECT_SERVICE_URL, Code, ConnectClient, GoogleLink, SignedIn, Transport};
use tokio::{io::AsyncWriteExt, net::TcpListener};

const RETURN_PATH: &str = "/connect-login";
/// Depois disso a pessoa desistiu, e a porta fecha.
const LIFETIME: Duration = Duration::from_secs(10 * 60);
const READ_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
enum Return { Code(String), Error(String) }

fn verifier() -> std::io::Result<String> { hangar_connect_client::crypto::random::<32>().map(|bytes| URL_SAFE_NO_PAD.encode(bytes)) }

fn challenge(verifier: &str) -> String { URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes())) }

fn failed() -> String { tr_shared("login_google_failed", &[]) }

/// O motivo que o serviço põe no retorno.
fn reason_text(reason: &str) -> String {
    tr_shared(match reason {
        "google_cancelled" => "login_google_cancelled",
        "google_email_unproven" => "login_google_unproven",
        _ => "login_google_failed",
    }, &[])
}

/// O retorno do login: `GET` no caminho combinado, com o código ou o motivo. O resto (ícone, outra página) é `None`.
fn parse_return(head: &str) -> Option<Return> {
    let mut line = head.lines().next()?.split(' ');
    let (method, target) = (line.next()?, line.next()?);
    let (path, query) = target.split_once('?')?;
    if method != "GET" || path != RETURN_PATH { return None; }
    let field = |name: &str| url::form_urlencoded::parse(query.as_bytes()).find(|(key, value)| key == name && !value.is_empty())
        .map(|(_, value)| value.into_owned());
    field("code").map(Return::Code).or_else(|| field("error").map(Return::Error))
}

async fn wait_return(listener: &TcpListener) -> Return {
    loop {
        let Ok((mut socket, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let head = tokio::time::timeout(READ_LIMIT, read_request_head(&mut socket)).await.ok().flatten();
        let Some(back) = head.as_deref().and_then(parse_return) else {
            let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        };
        let _ = socket.write_all(login_page(&tr_shared("login_google_page", &[])).as_bytes()).await;
        let _ = socket.shutdown().await;
        return back;
    }
}

/// A porta do retorno e o segredo de um pedido. Largar fecha a porta.
struct Round { listener: TcpListener, verifier: String, redirect: String }

impl Round {
    async fn open(failed: fn() -> String) -> Result<Self, String> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.map_err(|error| {
            crate::log_line(&format!("connect: a porta do retorno do Google não abriu codigo={:?}", error.kind()));
            failed()
        })?;
        let port = listener.local_addr().map_err(|_| failed())?.port();
        let verifier = verifier().map_err(|_| tr_shared("connect_error_secure_random", &[]))?;
        Ok(Self { listener, verifier, redirect: format!("http://127.0.0.1:{port}{RETURN_PATH}") })
    }

    /// O retorno e o segredo que o prova; `None`: a pessoa desistiu.
    async fn back(self) -> Option<(Return, String)> {
        let back = tokio::time::timeout(LIFETIME, wait_return(&self.listener)).await.ok()?;
        Some((back, self.verifier))
    }
}

/// A entrada inteira; `open` recebe o endereço do Google para o navegador. Largar o futuro fecha a porta. `Ok(None)`: o serviço
/// é de antes desta entrada.
pub(super) async fn sign_in<T: Transport>(client: &ConnectClient<T>, open: impl FnOnce(String) + Send) -> Result<Option<SignedIn>, String> {
    let round = Round::open(failed).await?;
    let url = match client.start_google_login(CONNECT_SERVICE_URL, &challenge(&round.verifier), &round.redirect).await {
        Ok(url) => url,
        Err(error) if error.status() == Some(404) => return Ok(None),
        Err(error) => return Err(failure_text(&error, false)),
    };
    open(url);
    let (back, verifier) = round.back().await.ok_or_else(failed)?;
    match back {
        Return::Error(reason) => Err(reason_text(&reason)),
        // Aqui "código errado" é o do navegador, que a pessoa não digitou.
        Return::Code(code) => client.finish_google_login(CONNECT_SERVICE_URL, &code, &verifier).await.map(Some)
            .map_err(|error| if error.code() == Code::ConnectCodeMismatch { failed() } else { failure_text(&error, false) }),
    }
}

fn link_failed() -> String { tr_shared("connect_google_failed", &[]) }

fn link_reason(reason: &str) -> String {
    if reason == "google_cancelled" { tr_shared("connect_google_cancelled", &[]) } else { link_failed() }
}

/// O endereço vem do servidor: só o do Google abre no navegador.
fn google_page(answer: &Value) -> Option<String> {
    answer["url"].as_str().filter(|url| url.starts_with("https://accounts.google.com/")).map(str::to_owned)
}

/// Sem resposta, do servidor ou do serviço, a frase é a da rede; recusa é o Google que não valeu.
fn finish_text(error: &Failure) -> String {
    if error.status.is_none() || error.code.as_deref() == Some("connect_service_unreachable") { connect::failure_text(error) } else { link_failed() }
}

/// Vincula o Google à conta do servidor de `api`, que é a de `host`. O navegador e a porta são deste computador.
pub(super) async fn link(api: &Api, host: &str, open: impl FnOnce(String) + Send) -> Result<GoogleLink, String> {
    let round = Round::open(link_failed).await?;
    let body = json!({"challenge": challenge(&round.verifier), "redirect": round.redirect.as_str()});
    let answer = api.server_send(reqwest::Method::POST, &["connect", "account-google"], Some(body), 15).await.map_err(|error| connect::failure_text(&error))?;
    open(google_page(&answer).ok_or_else(link_failed)?);
    let (code, verifier) = match round.back().await.ok_or_else(link_failed)? {
        (Return::Error(reason), _) => return Err(link_reason(&reason)),
        (Return::Code(code), verifier) => (code, verifier),
    };
    // Com o navegador aberto o servidor pode ter ido para outra conta: o vínculo não é dela.
    let status = connect::read_status(api).await.map_err(|error| connect::failure_text(&error))?;
    if status["host"].as_str() != Some(host) { return Err(link_failed()); }
    let answer = api.server_send(reqwest::Method::POST, &["connect", "account-google", "finish"], Some(json!({"code": code, "verifier": verifier})), 15).await
        .map_err(|error| finish_text(&error))?;
    serde_json::from_value(answer).map_err(|_| tr("invalid_response"))
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui; o nome explícito vence.
    use core::prelude::v1::test;
    use hangar_connect_client::{Error, Request, Response};
    use tokio::io::AsyncReadExt;

    #[test]
    fn the_challenge_is_the_hash_of_the_secret() {
        // Exemplo do RFC 7636.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(verifier().unwrap().len(), 43, "32 bytes em base64url");
    }

    #[test]
    fn only_the_login_return_is_taken() {
        let get = |target: &str| parse_return(&format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
        assert_eq!(get("/connect-login?code=a%2Fb"), Some(Return::Code("a/b".into())));
        assert_eq!(get("/connect-login?error=google_cancelled"), Some(Return::Error("google_cancelled".into())));
        for other in ["/favicon.ico", "/connect-login", "/connect-login?code=", "/outra?code=x"] { assert_eq!(get(other), None, "{other}"); }
        assert_eq!(parse_return("POST /connect-login?code=x HTTP/1.1\r\n\r\n"), None);
        assert_eq!(reason_text("google_cancelled"), tr_shared("login_google_cancelled", &[]));
        assert_eq!(reason_text("qualquer"), tr_shared("login_google_failed", &[]));
    }

    #[test]
    fn the_link_return_has_its_own_words() {
        assert_eq!(link_reason("google_cancelled"), tr_shared("connect_google_cancelled", &[]));
        for other in ["google_email_unproven", "qualquer"] { assert_eq!(link_reason(other), tr_shared("connect_google_failed", &[]), "{other}"); }
        let refused = |status, code: &str| Failure { status, code: Some(code.into()), ..Failure::local("network_error") };
        assert_eq!(finish_text(&refused(Some(502), "connect_service_failed")), link_failed());
        let unreachable = refused(Some(502), "connect_service_unreachable");
        assert_eq!(finish_text(&unreachable), connect::failure_text(&unreachable));
        let lost = Failure::local("network_error");
        assert_eq!(finish_text(&lost), connect::failure_text(&lost));
    }

    #[test]
    fn only_a_google_page_is_opened() {
        let page = "https://accounts.google.com/o/oauth2/v2/auth?state=s";
        assert_eq!(google_page(&json!({"url": page})).as_deref(), Some(page));
        for other in [json!({"url": "https://accounts.google.com.exemplo.com/"}), json!({"url": "http://accounts.google.com/"}), json!({"url": null}), json!({})] {
            assert_eq!(google_page(&other), None, "{other}");
        }
    }

    #[test]
    fn the_link_answer_is_the_settings_or_the_taken_address() {
        let read = |answer| serde_json::from_value::<GoogleLink>(answer).unwrap();
        assert_eq!(read(json!({"taken": "bia@gmail.com"})), GoogleLink::Taken { taken: "bia@gmail.com".into() });
        let linked = read(json!({"require_approval": false, "has_password": true, "google_available": true, "google": {"email": "ana@gmail.com", "removable": true}}));
        assert!(matches!(linked, GoogleLink::Linked(ref settings) if settings.google.as_ref().is_some_and(|google| google.removable && google.email == "ana@gmail.com")));
    }

    /// O serviço de antes desta entrada.
    struct OldService;

    impl Transport for OldService {
        fn send(&self, _: Request) -> impl Future<Output = Result<Response, Error>> + Send {
            std::future::ready(Ok(Response { status: 404, ..Response::default() }))
        }
        fn sleep(&self, _: std::time::Duration) -> impl Future<Output = ()> + Send { std::future::ready(()) }
        fn now(&self) -> std::time::Instant { unreachable!("a entrada não espera") }
    }

    #[tokio::test]
    async fn a_service_without_this_login_is_not_a_failure() {
        let signed = sign_in(&ConnectClient::new(OldService), |_| panic!("não há página do Google a abrir")).await;
        assert!(matches!(signed, Ok(None)), "a tela troca pela entrada com senha");
    }

    #[tokio::test]
    async fn the_port_skips_other_requests_and_answers_the_return() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let browser = tokio::spawn(async move {
            let mut answers = Vec::new();
            for target in ["/favicon.ico", "/connect-login?code=c0de"] {
                let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
                socket.write_all(format!("GET {target} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
                let mut answer = String::new();
                socket.read_to_string(&mut answer).await.unwrap();
                answers.push(answer);
            }
            answers
        });
        assert_eq!(wait_return(&listener).await, Return::Code("c0de".into()));
        let answers = browser.await.unwrap();
        assert!(answers[0].starts_with("HTTP/1.1 404") && answers[1].starts_with("HTTP/1.1 200"));
    }
}
