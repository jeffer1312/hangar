//! Falhas dos pedidos deste app no diário de uso do servidor que recebeu o pedido (`POST /api/diag`), nos nomes que o
//! Expo grava: o servidor as transforma em registros da telemetria. Só rota genérica, status e código; nunca endereço,
//! nome de sessão nem texto de erro.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use url::Url;

use super::{Api, recent::generic_route};

/// A mesma falha (evento, rota, código) sai uma vez a cada 30 s por servidor: servidor fora do ar não enche o diário.
const QUIET: Duration = Duration::from_secs(30);
/// Teto da tabela de quem já saiu: cheia de falhas recentes, a próxima fica de fora.
const MAX_KEYS: usize = 512;
const SEND_SECONDS: u64 = 10;
pub(super) const LIST_EVENTS: &str = "GET /api/sessions/events";

/// Quando cada chave saiu, contado de `EPOCH` (relógio monotônico do processo).
static SENT: LazyLock<Mutex<HashMap<String, Duration>>> = LazyLock::new(Default::default);
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// A versão de release deste app (`0.1.0.12588`); fora do formato que o servidor conta (1 a 4 números), não sai.
pub fn version() -> Option<&'static str> { numeric_version(env!("HANGAR_NATIVE_RELEASE")) }

/// Um evento no lote do diário, com o tipo do cliente, a versão e o horário: sem `ts` o servidor não marca a linha
/// para a coleta do dono.
pub fn batch(mut event: Value, now: DateTime<Utc>) -> Value {
    event["cliente"] = Value::from("native");
    if let Some(version) = version() { event["versao"] = Value::from(version); }
    if event["ts"].is_null() { event["ts"] = Value::from(now.to_rfc3339_opts(SecondsFormat::Millis, true)); }
    json!({"eventos": [event]})
}

pub(super) fn http_failure(api: &Api, method: &str, url: &Url, status: u16, code: Option<&str>) {
    report(api, http_line(method, url.path(), status, code));
}

pub(super) fn no_response(api: &Api, method: &str, url: &Url, error: &reqwest::Error) {
    report(api, no_response_line(method, url.path(), error.is_timeout(), transport_class(error)));
}

pub(super) fn stream_dropped(api: &Api, url: &Url, code: &str) { report(api, stream_line(url.path(), code)); }

pub(super) fn list_failed(api: &Api, detail: &str, code: &str) { report(api, list_line(detail, code)); }

/// Linha que o app monta sem texto livre (só código e números), como a contagem de exceções de uma página.
pub(crate) fn screen_line(api: &Api, line: Value) { report(api, line); }

/// A abertura do fluxo falhou: `sse.caiu` com o código e, na lista, `lista.falhou` (`conexao` sem resposta HTTP).
pub(super) fn stream_open_failed(api: &Api, url: &Url, list: bool, code: &str, answered: bool) {
    stream_dropped(api, url, code);
    if list { list_failed(api, LIST_EVENTS, if answered { code } else { "conexao" }); }
}

fn numeric_version(version: &str) -> Option<&str> {
    let parts: Vec<&str> = version.split('.').collect();
    ((1..=4).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))).then_some(version)
}

/// O código estável do servidor, o mesmo filtro do `apiFetchRes` do core.
fn stable_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    (1..=80).contains(&bytes.len()) && bytes[0].is_ascii_lowercase() && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

fn http_class(status: u16, code: Option<&str>) -> String {
    if status == 503 && code == Some("server_starting") { "server_starting".to_owned() } else { format!("http_{status}") }
}

/// Resposta com erro HTTP: `acao` para escrita, `leitura` para GET (304 não chega aqui).
fn http_line(method: &str, path: &str, status: u16, code: Option<&str>) -> Value {
    let route = format!("{method} {}", generic_route(path));
    let code = code.filter(|code| stable_code(code));
    let detail = code.map_or_else(|| route.clone(), |code| format!("{route} — {code}"));
    json!({"evento": if matches!(method, "GET" | "HEAD") { "leitura" } else { "acao" },
        "nivel": if status >= 500 { "erro" } else { "aviso" }, "codigo": status.to_string(), "detalhe": detail,
        "classe": http_class(status, code)})
}

/// Pedido sem resposta HTTP (conexão recusada, nome, TLS, prazo).
fn no_response_line(method: &str, path: &str, timeout: bool, class: Option<&str>) -> Value {
    let mut line = json!({"evento": "api.sem_rede", "nivel": "erro", "codigo": if timeout { "timeout" } else { "rede" },
        "detalhe": format!("{method} {}", generic_route(path))});
    if let Some(class) = class { line["classe"] = Value::from(class); }
    line
}

/// `code`: `silencio`, `servidor_fechou`, `rede`, `timeout` ou o status da abertura.
fn stream_line(path: &str, code: &str) -> Value {
    json!({"evento": "sse.caiu", "nivel": "aviso", "codigo": code, "detalhe": generic_route(path)})
}

/// `detail`: `GET /api/sessions` ou `GET /api/sessions/events`.
fn list_line(detail: &str, code: &str) -> Value {
    json!({"evento": "lista.falhou", "nivel": "erro", "tela": "lista", "codigo": code, "detalhe": detail})
}

/// A classe pelo tipo do erro, nunca pelo texto: o primeiro `io::Error` da cadeia que tem uma.
fn transport_class(error: &reqwest::Error) -> Option<&'static str> {
    if error.is_timeout() { return Some("timeout"); }
    let mut source = std::error::Error::source(error);
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<std::io::Error>() && let Some(class) = io_class(io.kind(), error.is_connect()) { return Some(class); }
        source = err.source();
    }
    None
}

/// `InvalidData` ao conectar é o aperto de mão do TLS (o rustls chega embrulhado assim).
fn io_class(kind: std::io::ErrorKind, connect: bool) -> Option<&'static str> {
    use std::io::ErrorKind::*;
    match kind {
        ConnectionRefused => Some("refused"),
        ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof => Some("reset"),
        TimedOut => Some("timeout"),
        HostUnreachable | NetworkUnreachable | NetworkDown | AddrNotAvailable => Some("unreachable"),
        InvalidData if connect => Some("tls"),
        _ => None,
    }
}

/// Sai uma vez por janela de `QUIET`; com a tabela cheia, as chaves vencidas saem antes. `now`: tempo desde `EPOCH`.
fn admit(sent: &mut HashMap<String, Duration>, key: String, now: Duration) -> bool {
    let fresh = |last: &Duration| now.saturating_sub(*last) < QUIET;
    if sent.get(&key).is_some_and(fresh) { return false; }
    if sent.len() >= MAX_KEYS { sent.retain(|_, last| fresh(&*last)); }
    if sent.len() >= MAX_KEYS { return false; }
    sent.insert(key, now);
    true
}

/// A chave do limite: servidor, evento, rota (sem o código do servidor) e `codigo`.
fn throttle_key(identity: &str, line: &Value) -> String {
    format!("{identity}|{}|{}|{}", line["evento"].as_str().unwrap_or_default(), route_of(line), line["codigo"].as_str().unwrap_or_default())
}

/// O `detalhe` sem o código do servidor.
fn route_of(line: &Value) -> &str {
    let detail = line["detalhe"].as_str().unwrap_or_default();
    detail.split_once(" — ").map_or(detail, |(route, _)| route)
}

/// Só a entrada do dono guardada no app (convite e servidor avulso ficam de fora) e nunca o próprio diário. Sem
/// resposta do `POST`, a linha some: o `native.log` continua com o que já ia para ele.
fn report(api: &Api, line: Value) {
    if route_of(&line).ends_with(" /api/diag") || !super::route::owner_entry(api.base.as_str()) { return; }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let key = throttle_key(api.base.as_str(), &line);
    if !admit(&mut SENT.lock().unwrap_or_else(|e| e.into_inner()), key, EPOCH.elapsed()) { return; }
    let body = batch(line, Utc::now());
    let api = api.clone();
    drop(runtime.spawn(async move {
        let url = api.server_url(&["diag"], &[]);
        let _ = api.client.post(url).json(&body).timeout(Duration::from_secs(SEND_SECONDS)).send().await;
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn version_is_one_to_four_numbers() {
        assert_eq!(numeric_version("0.1.0.12588"), Some("0.1.0.12588"));
        assert_eq!(numeric_version("7"), Some("7"));
        for bad in ["2026.11.29-ab12cd", "0.1.0.1.2", "0..1", "", "v1.2"] { assert_eq!(numeric_version(bad), None, "{bad}"); }
    }

    #[test]
    fn batch_carries_client_version_and_utc_time_and_keeps_a_given_time() {
        let now: DateTime<Utc> = "2026-11-29T10:00:00.125Z".parse().unwrap();
        let line = &batch(json!({"evento": "acao", "nivel": "aviso"}), now)["eventos"][0];
        assert_eq!((line["cliente"].as_str(), line["ts"].as_str()), (Some("native"), Some("2026-11-29T10:00:00.125Z")));
        assert_eq!(line.get("versao").and_then(Value::as_str), version());
        let kept = &batch(json!({"evento": "app.visible_time", "ts": "2026-11-29T09:00:00Z"}), now)["eventos"][0];
        assert_eq!(kept["ts"], "2026-11-29T09:00:00Z");
    }

    #[test]
    fn http_failure_is_action_or_read_with_the_stable_code_only() {
        assert_eq!(http_line("POST", "/api/sessions/minha-sessao/queue/q1/steer", 409, Some("erro_fila_ocupada")), json!({
            "evento": "acao", "nivel": "aviso", "codigo": "409", "classe": "http_409",
            "detalhe": "POST /api/sessions/*/queue/*/steer — erro_fila_ocupada"}));
        let read = http_line("GET", "/api/sessions/x/history", 500, Some("Texto Livre do erro"));
        assert_eq!((read["evento"].as_str(), read["nivel"].as_str(), read["detalhe"].as_str()),
            (Some("leitura"), Some("erro"), Some("GET /api/sessions/*/history")));
        assert_eq!(http_line("POST", "/api/sessions/x/input", 503, Some("server_starting"))["classe"], "server_starting");
        assert_eq!(http_line("GET", "/api/me", 404, None)["classe"], "http_404");
    }

    #[test]
    fn no_response_stream_and_list_lines_never_carry_names() {
        assert_eq!(no_response_line("DELETE", "/hangar/api/sessions/segredo", true, Some("timeout")), json!({
            "evento": "api.sem_rede", "nivel": "erro", "codigo": "timeout", "detalhe": "DELETE /api/sessions/*", "classe": "timeout"}));
        assert!(no_response_line("GET", "/api/me", false, None).get("classe").is_none());
        assert_eq!(stream_line("/api/sessions/segredo/events", "silencio"), json!({
            "evento": "sse.caiu", "nivel": "aviso", "codigo": "silencio", "detalhe": "/api/sessions/*/events"}));
        assert_eq!(stream_line("/api/sessions/events", "servidor_fechou")["detalhe"], "/api/sessions/events");
        assert_eq!(list_line("GET /api/sessions", "json_invalido"), json!({
            "evento": "lista.falhou", "nivel": "erro", "tela": "lista", "codigo": "json_invalido", "detalhe": "GET /api/sessions"}));
    }

    #[test]
    fn class_follows_the_io_kind() {
        use std::io::ErrorKind;
        assert_eq!(io_class(ErrorKind::ConnectionRefused, true), Some("refused"));
        assert_eq!(io_class(ErrorKind::ConnectionReset, false), Some("reset"));
        assert_eq!(io_class(ErrorKind::HostUnreachable, true), Some("unreachable"));
        assert_eq!(io_class(ErrorKind::InvalidData, true), Some("tls"));
        assert_eq!(io_class(ErrorKind::InvalidData, false), None);
        assert_eq!(io_class(ErrorKind::Other, true), None);
        assert!(stable_code("erro_fila_ocupada") && !stable_code("Erro") && !stable_code("1abc") && !stable_code(&"a".repeat(81)));
    }

    #[test]
    fn the_same_failure_leaves_once_every_thirty_seconds_per_server() {
        let mut sent = HashMap::new();
        let at = Duration::from_secs;
        let line = http_line("POST", "/api/sessions/a/input", 503, Some("runtime_unhealthy"));
        let other_code = http_line("POST", "/api/sessions/b/input", 503, Some("queue_io"));
        assert_eq!(throttle_key("s1", &line), throttle_key("s1", &other_code), "o código do servidor não abre outra vaga");
        assert!(admit(&mut sent, throttle_key("s1", &line), at(100)));
        assert!(!admit(&mut sent, throttle_key("s1", &line), at(129)));
        assert!(admit(&mut sent, throttle_key("s2", &line), at(129)), "cada servidor tem a sua vez");
        let other_status = http_line("POST", "/api/sessions/a/input", 500, None);
        assert!(admit(&mut sent, throttle_key("s1", &other_status), at(100)), "outro status é outra falha");
        assert!(admit(&mut sent, throttle_key("s1", &line), at(130)));
        assert_eq!(route_of(&http_line("POST", "/api/diag", 503, Some("runtime_unhealthy"))), "POST /api/diag", "o próprio diário fica de fora com ou sem código");
    }

    #[test]
    fn a_full_table_drops_expired_keys_first_and_refuses_when_all_are_fresh() {
        let mut sent = HashMap::new();
        for n in 0..MAX_KEYS { assert!(admit(&mut sent, format!("k{n}"), Duration::ZERO)); }
        assert!(!admit(&mut sent, "new".into(), Duration::from_secs(1)));
        assert!(admit(&mut sent, "new".into(), QUIET));
        assert_eq!(sent.len(), 1);
    }
}
