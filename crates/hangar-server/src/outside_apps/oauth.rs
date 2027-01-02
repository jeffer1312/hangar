//! O OAuth 2.1 que o app de fora percorre pela internet: descoberta, cadastro, página com o código e troca da credencial.
//! Só responde na entrada do Connect; a aprovação nunca sai daqui, é do dono no Hangar (`/api/outside-apps`).
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use hangar_core::http::json_response;
use hangar_outside_apps::oauth::{Client, OauthError};
use hangar_outside_apps::service::{ACCESS_TTL, Poll};
use hangar_outside_apps::{Authorize, Refusal, Tokens};
use serde_json::{Value, json};

use crate::mcp::outside::PATH as MCP_PATH;
use crate::routes::{AppState, on_connect_port};

pub(super) const RESOURCE_METADATA: &str = "/.well-known/oauth-protected-resource/mcp/apps";
const SERVER_METADATA: &str = "/.well-known/oauth-authorization-server";
const REGISTER: &str = "/mcp/apps/register";
const AUTHORIZE: &str = "/mcp/apps/authorize";
const STATUS: &str = "/mcp/apps/authorize/status";
const TOKEN: &str = "/mcp/apps/token";
const SCOPE: &str = "hangar";
const PAGE: &str = include_str!("authorize.html");

const PATHS: [&str; 8] = [RESOURCE_METADATA, "/.well-known/oauth-protected-resource", SERVER_METADATA,
    "/.well-known/oauth-authorization-server/mcp/apps", REGISTER, AUTHORIZE, STATUS, TOKEN];

pub(super) fn owns(path: &str) -> bool { PATHS.contains(&path) }

pub(super) fn router(st: Arc<AppState>) -> Router {
    Router::new()
        .route(PATHS[0], get(resource)).route(PATHS[1], get(resource))
        .route(PATHS[2], get(server)).route(PATHS[3], get(server))
        .route(REGISTER, post(register)).route(AUTHORIZE, get(authorize)).route(STATUS, get(status)).route(TOKEN, post(token))
        .layer(axum::middleware::from_fn(only_from_connect))
        .with_state(st)
}

async fn only_from_connect(req: Request, next: Next) -> Response {
    if on_connect_port(&req) { next.run(req).await } else { StatusCode::NOT_FOUND.into_response() }
}

/// Descoberta e troca são lidas também por app que roda numa página.
fn open(status: StatusCode, body: Value) -> Response {
    let mut response = json_response(status, body);
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn refused(error: OauthError) -> Response {
    let status = if error.0 == "invalid_client" { StatusCode::UNAUTHORIZED } else { StatusCode::BAD_REQUEST };
    open(status, json!({"error": error.0, "error_description": error.1}))
}

fn unavailable(refusal: Refusal) -> Response {
    if let Refusal::Io(error) = &refusal { tracing::warn!(code = "outside_apps_write_failed", %error, "apps de fora não gravados"); }
    open(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "temporarily_unavailable"}))
}

/// O endereço do Connect; antes de ele ser conhecido, o que o Caddy entregou.
fn issuer(st: &AppState, headers: &HeaderMap) -> String {
    super::origin(st).unwrap_or_else(|| {
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
        format!("https://{host}")
    })
}

async fn resource(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    st.outside_apps.noticed();
    let issuer = issuer(&st, &headers);
    open(StatusCode::OK, json!({"resource": format!("{issuer}{MCP_PATH}"), "authorization_servers": [issuer], "scopes_supported": [SCOPE],
        "bearer_methods_supported": ["header"], "resource_name": "Hangar"}))
}

async fn server(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    st.outside_apps.noticed();
    let issuer = issuer(&st, &headers);
    let at = |path: &str| format!("{issuer}{path}");
    open(StatusCode::OK, json!({"issuer": issuer, "authorization_endpoint": at(AUTHORIZE), "token_endpoint": at(TOKEN), "registration_endpoint": at(REGISTER),
        "response_types_supported": ["code"], "grant_types_supported": ["authorization_code", "refresh_token"], "scopes_supported": [SCOPE],
        "token_endpoint_auth_methods_supported": ["none"], "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true}))
}

async fn register(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let raw = to_bytes(req.into_body(), 16 * 1024).await.unwrap_or_default();
    let Ok(asked) = serde_json::from_slice::<Value>(&raw) else { return refused(OauthError("invalid_client_metadata", "corpo inválido")) };
    let client = match Client::register(&asked) { Ok(client) => client, Err(error) => return refused(error) };
    let client_id = match hangar_core::fs::off_runtime(|| st.outside_apps.seal(&client)) { Ok(id) => id, Err(refusal) => return unavailable(refusal) };
    open(StatusCode::CREATED, json!({"client_id": client_id, "client_name": client.name, "redirect_uris": client.redirects, "scope": SCOPE,
        "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"], "token_endpoint_auth_method": "none"}))
}

fn fields(raw: &[u8]) -> impl Fn(&str) -> String + '_ {
    move |name| form_urlencoded::parse(raw).find(|(key, _)| key == name).map(|(_, value)| value.into_owned()).unwrap_or_default()
}

async fn authorize(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let words = Words::of(req.headers());
    let query = req.uri().query().unwrap_or_default().to_owned();
    let field = fields(query.as_bytes());
    let ask = Authorize { client_id: field("client_id"), redirect_uri: field("redirect_uri"), response_type: field("response_type"), state: field("state"),
        code_challenge: field("code_challenge"), code_challenge_method: field("code_challenge_method") };
    let client = match st.outside_apps.check(&ask) {
        Ok(client) => client,
        Err((_, Some(back))) => return redirect(&back),
        // Sem endereço de retorno de confiança, o erro fica aqui.
        Err((_, None)) => return page(&words, StatusCode::BAD_REQUEST, "gone", None),
    };
    match st.outside_apps.ask(&client, ask) {
        Ok(browser) => page(&words, StatusCode::OK, "waiting", Some((browser.ticket.as_str(), browser.code.as_str(), browser.name.as_str()))),
        Err(_) => page(&words, StatusCode::FORBIDDEN, "closed", None),
    }
}

fn redirect(to: &str) -> Response {
    match HeaderValue::from_str(to) {
        Ok(to) => (StatusCode::FOUND, [(header::LOCATION, to), (header::CACHE_CONTROL, HeaderValue::from_static("no-store"))]).into_response(),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn status(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let query = req.uri().query().unwrap_or_default().to_owned();
    let ticket = fields(query.as_bytes())("ticket");
    let answer = match st.outside_apps.poll(&ticket, &issuer(&st, req.headers())) {
        Poll::Waiting => json!({"state": "waiting"}),
        Poll::Declined => json!({"state": "declined", "url": st.outside_apps.declined_back(&ticket)}),
        Poll::Go(url) => json!({"state": "go", "url": url}),
        Poll::Gone => json!({"state": "gone"}),
    };
    let mut response = json_response(StatusCode::OK, answer);
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn token(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let raw = to_bytes(req.into_body(), 16 * 1024).await.unwrap_or_default();
    let field = fields(&raw);
    let service = &st.outside_apps;
    let given = match field("grant_type").as_str() {
        "authorization_code" => hangar_core::fs::off_runtime(|| service.exchange(&field("code"), &field("client_id"), &field("redirect_uri"), &field("code_verifier"))),
        "refresh_token" => hangar_core::fs::off_runtime(|| service.refresh(&field("refresh_token"), &field("client_id"))),
        _ => return refused(OauthError("unsupported_grant_type", "use authorization_code ou refresh_token")),
    };
    match given {
        Ok(Some(Tokens { access, refresh })) => open(StatusCode::OK, json!({"access_token": access, "token_type": "Bearer", "expires_in": ACCESS_TTL,
            "refresh_token": refresh, "scope": SCOPE})),
        Ok(None) => refused(OauthError("invalid_grant", "código ou renovação sem validade; autorize de novo no Hangar")),
        Err(refusal) => unavailable(refusal),
    }
}

/// A página abre no navegador do app, antes de qualquer conta: o idioma é o do navegador.
struct Words { lang: &'static str, all: Value }

impl Words {
    fn of(headers: &HeaderMap) -> Self {
        let first = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        if first.trim_start().to_ascii_lowercase().starts_with("pt") || first.is_empty() {
            return Self { lang: "pt-BR", all: json!({
                "waiting": ["{name} quer usar o seu Hangar", "Abra o Hangar e toque em Autorizar se aparecer este mesmo código."],
                "wait": "Esperando você autorizar no Hangar",
                "go": ["Autorizado", "Você já pode voltar para o app."],
                "back": "Voltando para o app",
                "declined": ["Você não autorizou", "Nada foi conectado. Para tentar de novo, comece pelo Hangar."],
                "gone": ["Este pedido não vale mais", "Comece de novo no Hangar, em Configurações › Hangar em outros apps."],
                "closed": ["Comece pelo Hangar", "Abra Configurações › Hangar em outros apps, escolha este app e depois recarregue esta página."],
            }) };
        }
        Self { lang: "en", all: json!({
            "waiting": ["{name} wants to use your Hangar", "Open Hangar and tap Authorize if you see this same code."],
            "wait": "Waiting for you to authorize in Hangar",
            "go": ["Authorized", "You can go back to the app now."],
            "back": "Going back to the app",
            "declined": ["You did not authorize it", "Nothing was connected. To try again, start from Hangar."],
            "gone": ["This request is no longer valid", "Start again in Hangar, under Settings › Hangar in other apps."],
            "closed": ["Start from Hangar", "Open Settings › Hangar in other apps, choose this app, then reload this page."],
        }) }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// `asked`: `(bilhete, código, nome)`. O nome é do app e entra por último, já escapado: nada depois dele é trocado.
fn page(words: &Words, status: StatusCode, state: &str, asked: Option<(&str, &str, &str)>) -> Response {
    let (ticket, code, name) = asked.unwrap_or_default();
    let nonce = hangar_core::ids::random_hex(16);
    let digits: String = code.chars().map(|digit| format!("<span>{digit}</span>")).collect();
    let word = |at: usize| words.all[state][at].as_str().unwrap_or_default();
    // `<` dentro do JSON fecharia o `script` que o guarda.
    let all = words.all.to_string().replace('<', "\\u003c");
    let html = PAGE.replace("__LANG__", words.lang).replace("__NONCE__", &nonce).replace("__STATE__", state).replace("__TICKET__", ticket)
        .replace("__CODE__", code).replace("__DIGITS__", &digits).replace("__WAIT__", words.all["wait"].as_str().unwrap_or_default())
        .replace("__WORDS__", &all).replace("__TEXT__", word(1)).replace("__TITLE__", &word(0).replace("{name}", &escape(name)));
    let policy = format!("default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'");
    let mut response = (status, Body::from(html)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if let Ok(policy) = HeaderValue::from_str(&policy) { headers.insert(header::CONTENT_SECURITY_POLICY, policy); }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_paths_are_open() {
        for path in PATHS { assert!(super::super::owns(path), "{path}"); }
        for path in ["/mcp", "/mcp/", "/mcp/assistant/", "/mcp/apps/outro", "/api/outside-apps", "/mcp/apps/%61uthorize"] { assert!(!super::super::owns(path), "{path}"); }
        assert!(super::super::owns("/mcp/apps") && super::super::owns("/mcp/apps/"));
    }

    #[tokio::test]
    async fn a_hostile_app_name_stays_text() {
        let response = page(&Words::of(&HeaderMap::new()), StatusCode::OK, "waiting", Some(("t", "0481", "<script>alert(1)</script>__WORDS__")));
        assert_eq!(response.headers()[header::X_FRAME_OPTIONS], "DENY");
        let html = String::from_utf8(to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
        assert!(!html.contains("<script>alert(1)") && html.contains("&lt;script&gt;alert(1)"));
        assert!(html.contains("<span>0</span><span>4</span><span>8</span><span>1</span>"));
    }
}
