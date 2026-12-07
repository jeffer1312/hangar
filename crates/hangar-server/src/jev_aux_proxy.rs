//! Proxy do modelo auxiliar do Jev: a sessão e o Computer Use chamam `/api/jev/aux/proxy/chat/completions` com a
//! senha interna; o servidor troca pela chave gravada, repassa ao provedor e soma o `usage` da resposta
//! (`hangar-jev-aux-usage`). `GET /api/jev/aux/uso` devolve o total da chave atual, só ao dono.

use crate::routes::{AppState, cors, gate, pass};
use crate::session_write::{detail_body, json_response};
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use futures_util::StreamExt;
use hangar_jev_aux_usage as usage;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Pedido com print de tela (Computer Use) passa folgado.
const MAX_BODY: usize = 64 * 1024 * 1024;
/// Resposta sem streaming lida inteira para achar o `usage`.
const MAX_REPLY: usize = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(300);

fn failure(status: StatusCode, code: &str, msg: &str) -> Response { json_response(status, detail_body(code, msg, json!({}))) }

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// Endereço e chave gravados; sem endereço, o CLIProxy local, como o Computer Use já fazia.
fn destination(runtime: &Value) -> Option<(reqwest::Url, String)> {
    let (url, key) = crate::jev_aux::saved_in(runtime);
    let url = if url.is_empty() { crate::jev_aux::CLIPROXY_URL.to_owned() } else { url };
    Some((crate::jev_aux::normalized(&url)?, key))
}

/// Um cliente para todas as chamadas: as conexões ao provedor são reaproveitadas. Sem redirect: um 30x
/// levaria a chave a outro host.
fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| crate::http_client().redirect(reqwest::redirect::Policy::none()).build().map_err(|e| e.to_string()))
        .as_ref().map_err(Clone::clone)
}

/// Do pedido só o modelo, a reserva quando a resposta não diz o dela; o resto (o print do Computer Use)
/// não é copiado.
#[derive(serde::Deserialize)]
struct Asked { model: Option<String> }

/// Grava antes de a resposta terminar, para quem lê o total logo depois já ver a chamada; falha vai ao log e
/// nunca muda a resposta.
async fn record(home: PathBuf, key: String, model: String, counts: usage::Counts) {
    let kind = match tokio::task::spawn_blocking(move || usage::record(&home, &key, &model, counts, now())).await {
        Ok(Ok(())) => return,
        Ok(Err(error)) => format!("{:?}", error.kind()),
        Err(_) => "task".to_owned(),
    };
    tracing::warn!(code = "jev_aux_usage_record_failed", kind = %kind, "soma de tokens do auxiliar não gravada");
}

pub async fn proxy(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let presented = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").trim().to_owned();
    if !usage::token_matches(&st.cfg.auth_token, &presented) {
        return failure(StatusCode::UNAUTHORIZED, "erro_jev_aux_proxy_senha", "senha do proxy do auxiliar inválida");
    }
    let Ok(body) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else {
        return failure(StatusCode::PAYLOAD_TOO_LARGE, "erro_corpo_invalido", "corpo grande demais");
    };
    let asked = serde_json::from_slice::<Asked>(&body).ok().and_then(|asked| asked.model);
    let (claude_dir, home) = (st.accounts.env.claude_base.clone(), st.accounts.env.home.clone());
    // Configuração ilegível não cai na chave vazia: a soma dela trocaria a da chave de verdade.
    let read = tokio::task::spawn_blocking(move || crate::jev_aux::read_runtime_checked(&claude_dir).map(|config|
        (crate::jev_aux::session_helps(|k| config[k].clone()), destination(&config)))).await;
    // As recusas são 403: o hangar-preview as lê como recusa da conta e devolve a dúvida à sessão.
    let (by_session, target) = match read {
        Ok(Ok(read)) => read,
        _ => return failure(StatusCode::FORBIDDEN, "erro_jev_aux_config_ilegivel", "a configuração do auxiliar não pôde ser lida"),
    };
    if by_session {
        return failure(StatusCode::FORBIDDEN, "erro_jev_aux_pela_sessao", "o auxiliar está desligado: a ajuda é pela sessão");
    }
    let Some((base, key)) = target else {
        return failure(StatusCode::FORBIDDEN, "erro_jev_aux_url", "o endereço do auxiliar não é http:// nem https://");
    };
    let client = match client() {
        Ok(client) => client,
        Err(error) => return failure(StatusCode::INTERNAL_SERVER_ERROR, "erro_jev_aux_proxy", &error),
    };
    let mut url = base.clone();
    url.set_path(&format!("{}/chat/completions", base.path().trim_end_matches('/')));
    let mut request = client.post(url).header(header::CONTENT_TYPE, "application/json").body(body);
    if !key.is_empty() { request = request.bearer_auth(&key); }
    // O prazo vale até os cabeçalhos: um stream longo não é cortado no meio.
    let upstream = match tokio::time::timeout(TIMEOUT, request.send()).await {
        Ok(Ok(upstream)) => upstream,
        Ok(Err(error)) => return failure(StatusCode::BAD_GATEWAY, "erro_jev_aux_proxy", &crate::jev_aux::without_key(&error.to_string(), &key)),
        Err(_) => return failure(StatusCode::GATEWAY_TIMEOUT, "erro_jev_aux_proxy", "o provedor do auxiliar não respondeu"),
    };
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let kind = upstream.headers().get(header::CONTENT_TYPE).cloned();
    let streaming = kind.as_ref().and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/event-stream"));
    let mut response = if streaming && status.is_success() {
        let tally = Arc::new(Mutex::new(Tally { scan: usage::StreamScan::default(), home, key, asked, done: false }));
        let feed = tally.clone();
        let chunks = upstream.bytes_stream().inspect(move |chunk| {
            if let (Ok(bytes), Ok(mut tally)) = (chunk, feed.lock()) { tally.scan.feed(bytes); }
        });
        // No fim, antes de o corpo terminar; o cliente que larga o stream antes deixa a soma para o `Drop`.
        let end = futures_util::stream::once(async move {
            let done = tally.lock().ok().and_then(|mut tally| tally.take());
            if let Some((home, key, model, counts)) = done { record(home, key, model, counts).await; }
            Ok::<_, reqwest::Error>(bytes::Bytes::new())
        });
        Response::new(Body::from_stream(chunks.chain(end)))
    } else {
        let bytes = match read_capped(upstream).await {
            Ok(bytes) => bytes,
            Err(error) => return failure(StatusCode::BAD_GATEWAY, "erro_jev_aux_proxy", &crate::jev_aux::without_key(&error, &key)),
        };
        if status.is_success() && let Ok(reply) = serde_json::from_slice::<Value>(&bytes) && let Some(counts) = usage::usage_of(&reply) {
            record(home, key, usage::model_of(&reply, asked.as_deref()), counts).await;
        }
        Response::new(Body::from(bytes))
    };
    *response.status_mut() = status;
    if let Some(kind) = kind { response.headers_mut().insert(header::CONTENT_TYPE, kind); }
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A soma de um stream: gravada uma vez, no fim ou quando o corpo é descartado antes dele.
struct Tally {
    scan: usage::StreamScan,
    home: PathBuf,
    key: String,
    asked: Option<String>,
    done: bool,
}

impl Tally {
    fn take(&mut self) -> Option<(PathBuf, String, String, usage::Counts)> {
        if std::mem::replace(&mut self.done, true) { return None; }
        let (model, counts) = std::mem::take(&mut self.scan).finish(self.asked.as_deref())?;
        Some((self.home.clone(), self.key.clone(), model, counts))
    }
}

impl Drop for Tally {
    fn drop(&mut self) {
        if let Some((home, key, model, counts)) = self.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(record(home, key, model, counts));
        }
    }
}

async fn read_capped(mut upstream: reqwest::Response) -> Result<bytes::Bytes, String> {
    let mut out = Vec::new();
    while let Some(chunk) = upstream.chunk().await.map_err(|e| e.to_string())? {
        if out.len() + chunk.len() > MAX_REPLY { return Err("resposta do provedor grande demais".into()); }
        out.extend_from_slice(&chunk);
    }
    Ok(out.into())
}

pub async fn usage_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if !owner { return pass(&st, req, &fwd).await; }
    let (claude_dir, home) = (st.accounts.env.claude_base.clone(), st.accounts.env.home.clone());
    // Sem saber a chave (configuração ilegível, endereço inválido), não há leitura: ela zeraria a soma.
    let read = tokio::task::spawn_blocking(move || {
        let Ok(config) = crate::jev_aux::read_runtime_checked(&claude_dir) else { return Err("erro_jev_aux_config_ilegivel") };
        let Some((_, key)) = destination(&config) else { return Err("erro_jev_aux_url") };
        Ok(usage::report(&home, &key, now()))
    }).await;
    let mut resp = match read {
        Ok(Ok(Ok(report))) => json_response(StatusCode::OK, serde_json::to_value(report).unwrap_or(Value::Null)),
        Ok(Err(code)) => failure(StatusCode::CONFLICT, code, "a chave do auxiliar não pôde ser lida da configuração"),
        other => {
            let kind = match other { Ok(Ok(Err(error))) => format!("{:?}", error.kind()), _ => "task".to_owned() };
            tracing::warn!(code = "jev_aux_usage_unreadable", kind = %kind, "soma de tokens do auxiliar ilegível");
            failure(StatusCode::INTERNAL_SERVER_ERROR, "erro_jev_aux_uso_ilegivel", "a soma de tokens do auxiliar não pôde ser lida")
        }
    };
    cors(req.headers(), resp.headers_mut());
    resp
}
