mod agent_models;
pub mod dto;
pub mod bench;
pub mod bench_duel;
pub mod bench_request;
pub mod download;
pub mod diary;
pub mod orgs;
pub mod webhooks;
pub mod music;
mod local;
pub(crate) mod main_machine;
mod recent;
pub(crate) use local::is_loopback;
pub use recent::RecentFailure;
pub mod route;
pub mod sse;
mod session_defaults;
pub use session_defaults::{AccountMode, SessionOptions};
mod tour_progress;

use std::time::Duration;
use reqwest::{Client, Method, Response, StatusCode, header};
use serde_json::{Value, json};
use url::Url;
use dto::{ChatEvent, CommandInfo, Delivery, MediaGap, PairResult, SessionInfo, UploadFile, Uploaded};

const MESSAGE_SOURCE: &str = "X-Hangar-Message-Source";
/// Só nas mensagens da pessoa: o servidor diz de qual app e de qual computador ela escreveu.
const CLIENT: &str = "X-Hangar-Client";
const MACHINE: &str = "X-Hangar-Machine";

/// A origem do pedido; a da pessoa leva junto o app e o computador, para o servidor dizer à sessão de onde ela escreveu.
fn with_source(req: reqwest::RequestBuilder, source: &str) -> reqwest::RequestBuilder {
    let req = req.header(MESSAGE_SOURCE, source);
    if source != "person" { return req; }
    // Lido uma vez; nome que não cabe num cabeçalho faria o envio inteiro falhar, e aí a mensagem vai sem ele.
    static NAME: std::sync::LazyLock<Option<header::HeaderValue>> =
        std::sync::LazyLock::new(|| crate::app::computer_name().and_then(|name| header::HeaderValue::from_str(&name).ok()));
    let req = req.header(CLIENT, "desktop");
    match &*NAME { Some(name) => req.header(MACHINE, name.clone()), None => req }
}

/// O JSON de uma rota no tipo dela; corpo em outra forma é a falha local `invalid_response`.
fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))
}

/// Só para medir a abertura de uma sessão: `HANGAR_NATIVE_OPEN_TRACE=1` escreve no stderr cada etapa, em ms desde o
/// clique (`open_trace_start`). Sem a variável, nada é formatado nem escrito.
pub fn open_trace(stage: impl FnOnce() -> String) {
    if !open_trace_on() { return; }
    let Some(start) = open_trace_clock().lock().ok().and_then(|clock| *clock) else { return };
    eprintln!("open_trace {:>8.1} {}", start.elapsed().as_secs_f64() * 1000., stage());
}

pub fn open_trace_start(name: &str) {
    if !open_trace_on() { return; }
    if let Ok(mut clock) = open_trace_clock().lock() { *clock = Some(std::time::Instant::now()); }
    open_trace(|| format!("select {name}"));
}

pub fn open_trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("HANGAR_NATIVE_OPEN_TRACE").is_some())
}

fn open_trace_clock() -> &'static std::sync::Mutex<Option<std::time::Instant>> {
    static CLOCK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    &CLOCK
}

pub const MAX_BYTES: u64 = 100 * 1024 * 1024;
const UPLOAD_SECONDS: u64 = 180;
/// Espera pelos cabeçalhos de um anexo baixado, antes do prazo de silêncio do corpo: o servidor pode demorar a começar.
const HEADERS_SECONDS: u64 = UPLOAD_SECONDS;
/// Reabrir a sessão: o servidor espera até 5 min o Claude novo e, se falhar, mais 5 min a volta.
pub const REOPEN_SECONDS: u64 = 720;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
/// `Memory` é o anexo ainda no compositor (nome, bytes): não passa pela rede. `Assistant` é o anexo do dono no cofre do
/// Assistente, fora de qualquer sessão (`/api/assistant/uploads`).
pub enum Source { Upload(String), Cited(String), Workspace(String), Transcript(String, usize), Remote(String), Memory(String, Shared), Assistant(String) }

/// Bytes de um anexo na chave do cache do visor: iguais pelo endereço, não pelo conteúdo. Comparar e fazer hash de uma
/// imagem inteira a cada abertura custava milissegundos, e o `Debug` imprimia os bytes no rastro.
#[derive(Clone)]
pub struct Shared(pub std::sync::Arc<Vec<u8>>);

impl PartialEq for Shared { fn eq(&self, other: &Self) -> bool { std::sync::Arc::ptr_eq(&self.0, &other.0) } }
impl Eq for Shared {}
impl std::hash::Hash for Shared { fn hash<H: std::hash::Hasher>(&self, state: &mut H) { std::sync::Arc::as_ptr(&self.0).hash(state) } }
impl std::fmt::Debug for Shared { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{} bytes", self.0.len()) } }

/// Resposta da rota do Mermaid: a imagem com o tamanho de exibição (px CSS), o erro do diagrama ou a falha tentável.
#[derive(Clone, Debug, PartialEq)]
pub enum MermaidReply {
    Image { png: Vec<u8>, width: f32, height: f32 },
    /// 422: a mensagem do parser.
    Invalid(String),
    /// Vale tentar de novo: 503 (com o motivo do servidor), rede ou prazo.
    Unavailable(MermaidRetry),
    /// Outra tentativa daria o mesmo resultado.
    Refused(MermaidRefusal),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MermaidRetry { Busy(String), Offline, Timeout }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MermaidRefusal {
    BadRequest,
    Unauthorized,
    Gone,
    /// 404 (servidor sem a rota ou convidado) e 403: a rota não é para este acesso; a tela mostra só o código.
    Hidden,
    /// Resposta fora do contrato (outro status, PNG sem tamanho).
    Other,
}

/// O status de uma resposta de erro do Mermaid; `message` é o motivo que o 503 traz.
pub fn mermaid_failure(status: u16, message: String) -> MermaidReply {
    match status {
        422 => MermaidReply::Invalid(message),
        // 502 e 504 vêm do proxy no caminho e passam: indisponível, como o 503.
        502..=504 => MermaidReply::Unavailable(MermaidRetry::Busy(message)),
        400 => MermaidReply::Refused(MermaidRefusal::BadRequest),
        401 => MermaidReply::Refused(MermaidRefusal::Unauthorized),
        410 => MermaidReply::Refused(MermaidRefusal::Gone),
        403 | 404 => MermaidReply::Refused(MermaidRefusal::Hidden),
        _ => MermaidReply::Refused(MermaidRefusal::Other),
    }
}

// `plain` busca mídia de terceiros: nunca leva o token do servidor. `photo` é o da foto de perfil de colega
// (`orgs::photo_client`).
#[derive(Clone)]
pub struct Api { client: Authed, plain: Client, photo: Client, base: Url, token: String }

/// Cliente com a senha do dono. Pedido à origem do Connect sai com a credencial de aparelho: lá a senha é recusada.
#[derive(Clone)]
struct Authed { owner: Client, identity: String }

impl Authed {
    fn get(&self, url: Url) -> reqwest::RequestBuilder { self.request(Method::GET, url) }
    fn post(&self, url: Url) -> reqwest::RequestBuilder { self.request(Method::POST, url) }
    fn delete(&self, url: Url) -> reqwest::RequestBuilder { self.request(Method::DELETE, url) }
    fn request(&self, method: Method, url: Url) -> reqwest::RequestBuilder {
        match route::credential(&self.identity, &url) {
            route::Credential::Owner => self.owner.request(method, url),
            route::Credential::Device(client, _) => client.request(method, url),
            // A senha do dono nunca vai ao Connect: o pedido falha no `send`, sem abrir conexão.
            route::Credential::Blocked => self.owner.request(method, route::blocked_url()),
        }
    }
}

/// O método que saiu de fato, guardado na resposta por `send_by`: a falha leva ele, não o rótulo de quem conferiu.
#[derive(Clone)]
struct SentMethod(Method);

/// Envio de um pedido do dono ao servidor (`Authed`): a falha sem resposta vai ao diário do servidor num ponto só, e a
/// resposta leva o método para a falha com status.
trait SendBy {
    fn send_by(self, api: &Api) -> impl std::future::Future<Output = reqwest::Result<Response>> + Send + '_;
}

impl SendBy for reqwest::RequestBuilder {
    fn send_by(self, api: &Api) -> impl std::future::Future<Output = reqwest::Result<Response>> + Send + '_ {
        let (client, request) = self.build_split();
        async move {
            let request = request?;
            let (method, url) = (request.method().clone(), request.url().clone());
            match client.execute(request).await {
                Ok(mut response) => {
                    response.extensions_mut().insert(SentMethod(method));
                    Ok(response)
                }
                // Sem host é a recusa local do Connect (`route::blocked_url`): nada saiu daqui.
                Err(error) => {
                    if url.host_str().is_some() { diary::no_response(api, method.as_str(), &url, &error); }
                    Err(error)
                }
            }
        }
    }
}

/// Cliente que leva `token` em todo pedido, sem seguir redirecionamento.
fn bearer_client(token: &str) -> Result<Client, Failure> {
    let mut value = header::HeaderValue::from_str(&format!("Bearer {}", token.trim()))
        .map_err(|_| Failure::local("invalid_token"))?;
    value.set_sensitive(true);
    let mut headers = header::HeaderMap::new();
    headers.insert(header::AUTHORIZATION, value);
    Client::builder().default_headers(headers).connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none()).build().map_err(|_| Failure::local("network_error"))
}

/// Escolha capturada antes do ditado; a resposta não troca seu modo, modelo ou destino.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictationOptions {
    pub mode: String,
    pub model: Option<String>,
    pub generation: Option<String>,
    pub account: Option<String>,
    pub rust_capable: bool,
    pub include_recent_messages: bool,
}
impl Default for DictationOptions {
    fn default()->Self {Self{mode:"none".into(),model:None,generation:None,account:None,rust_capable:false,include_recent_messages:false}}
}

impl Api {
    pub fn server_address(&self) -> String {
        format!("{}{}", self.base.origin().ascii_serialization(), self.base.path().trim_end_matches('/'))
    }

    /// Falhas recentes deste servidor (até 50, mais recentes primeiro), pelo endereço salvo e pela rota de agora.
    // shortcut: a rede local de uma rota já esquecida não entra; guardar por identidade se isso fizer falta.
    pub fn recent_failures(&self) -> Vec<RecentFailure> {
        recent::recent(&[recent::origin(&self.base), recent::origin(&self.route())])
    }
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub status: Option<u16>,
    pub detail: String,
    pub retry_after: Option<u64>,
    pub uncertain: bool,
    /// O código do envelope `{code, params, msg}` da resposta, quando veio: quem precisa decidir pela recusa
    /// (e não pelo status) olha aqui, porque o `detail` já é a frase traduzida.
    pub code: Option<String>,
}

impl Failure {
    pub fn local(detail: impl Into<String>) -> Self {
        Self { status: None, detail: detail.into(), retry_after: None, uncertain: false, code: None }
    }
    fn transport(post: bool) -> Self {
        Self { uncertain: post, ..Self::local(if post { "delivery_uncertain" } else { "network_error" }) }
    }
    /// `/input` que nem saiu daqui: o texto volta ao campo sem o risco de duplicar.
    fn not_sent() -> Self { Self::local("send_not_sent") }
    /// Sem resposta: entra nas falhas recentes do servidor com status 0.
    fn lost(method: &str, error: &reqwest::Error, post: bool) -> Self {
        if let Some(url) = error.url() { recent::record(method, url, 0, Some("transport")); }
        Self::transport(post)
    }
}

/// O `code` do envelope `{"detail": {code, params, msg}}`; `detail` em texto ou em lista não tem código.
fn envelope_code(body: Option<&Value>) -> Option<String> {
    let body = body?;
    // As rotas das chaves mandam `{"code", "detail": "texto"}`; as outras, `{"detail": {"code"}}`.
    body.get("detail").and_then(|detail| detail.get("code")).or_else(|| body.get("code"))?.as_str().map(str::to_owned)
}

/// Recusa ou aviso de grupo `{code, params}`: a frase do web pelo código.
pub fn group_text(envelope: &Value) -> Option<String> {
    let code = envelope.get("code")?.as_str()?;
    if !(code.starts_with("erro_grupo_") || code.starts_with("erro_pareamento_") || matches!(code, "groups_need_rust_server"
        | "erro_contrato_mudou" | "erro_link_remoto" | "erro_sessao_nao_pareada" | "erro_sessao_sem_grupo" | "erro_sem_grupo" | "erro_peer_nao_avisado"
        | "erro_group_message_tempestade")) { return None; }
    envelope_text(envelope)
}

/// Corpo de `PUT /api/sessions/{name}/pair/tag`: texto aparado e cor; vazio vira nulo, e os dois nulos tiram a etiqueta.
pub fn group_tag_body(label: &str, color: Option<&str>) -> Value {
    let label = label.trim();
    json!({"label": (!label.is_empty()).then_some(label), "color": color.filter(|c| !c.is_empty())})
}

/// Rota que o servidor não conhece: 405, ou 404 sem código (a recusa de sessão inexistente vem com código).
pub fn route_missing(error: &Failure) -> bool { error.status == Some(405) || (error.status == Some(404) && error.code.is_none()) }

/// `{code, params}` pela frase do web; `None` = código sem frase.
fn envelope_text(envelope: &Value) -> Option<String> {
    let code = envelope.get("code")?.as_str()?;
    let params = envelope.get("params").and_then(Value::as_object)
        .map(|p| p.iter().map(|(k, v)| (k.clone(), param_text(v))).collect()).unwrap_or_default();
    crate::i18n::tr_web(code, &params)
}

/// Parâmetro como o `fmtParam` do web: lista com `; `, envelope traduzido (sem frase, o `msg`), `{sessao, erro}` como `sessao: erro`.
fn param_text(v: &Value) -> String {
    match v {
        Value::Array(items) => items.iter().map(param_text).collect::<Vec<_>>().join("; "),
        Value::String(s) => s.clone(),
        Value::Object(o) if o.get("code").is_some_and(Value::is_string) => envelope_text(v)
            .or_else(|| o.get("msg").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| o["code"].as_str().unwrap_or_default().to_owned()),
        Value::Object(o) if o.contains_key("sessao") && o.contains_key("erro") => format!("{}: {}", param_text(&o["sessao"]), param_text(&o["erro"])),
        other => other.to_string(),
    }
}

/// Aviso de uma resposta que deu certo: a frase traduzida; código sem frase fica com o texto do servidor.
pub fn warning_text(warning: &Value) -> String {
    match warning {
        Value::String(text) => text.clone(),
        _ => envelope_text(warning).or_else(|| warning.get("msg").and_then(Value::as_str).map(str::to_owned)).unwrap_or_else(|| warning.to_string()),
    }
}

/// A chave da frase de um código da abertura ou da troca de vida da sessão, e a da família dele.
fn session_life_key(code: &str) -> Option<(&str, Option<&'static str>)> {
    let family = [("lifecycle_", "session_lifecycle_failed"), ("relaunch_", "session_relaunch_failed"), ("heal_", "session_heal_failed")]
        .into_iter().find(|(prefix, _)| code.starts_with(prefix)).map(|(_, key)| key);
    match code {
        "session_patch_stale" | "session_patch_owner" | "session_patch_field" | "session_clear_cano_pid" => Some(("session_record_failed", None)),
        "codex_terminal_starting" | "runtime_unhealthy" | "erro_cliproxy_conta" | "erro_codex_catalogo_invalido" | "erro_codex_escolha_invalida"
        | "erro_codex_nao_reiniciou" | "erro_codex_reiniciando" | "erro_conta_criadora" | "erro_corpo_invalido" | "erro_criadora_ilegivel"
        | "erro_modo_desconhecido" | "erro_modo_padrao_ilegivel" | "erro_perfil_so_omp" | "erro_permissao_ocupada" | "erro_permissao_picker"
        | "erro_plano_fora_da_tela" | "erro_recarregar_so_sem_terminal" | "erro_nome_em_uso" | "erro_cwd_inexistente"
        | "erro_config_dir_invalido" | "erro_fora_da_pasta" | "erro_convidado_modo_permissao" | "erro_motor_invalido" | "erro_motor_sem_claude" | "erro_permissao_invalida"
        | "erro_permissao_so_claude" | "erro_provedor_offline" | "erro_provider_sessao_invalido" | "erro_conta_reconciliacao_falhou"
        | "erro_grupo_limpeza_falhou" | "erro_troca_modo" | "erro_recarregar" | "erro_retomar" | "erro_recarregar_sem_terminal" => Some((code, None)),
        _ => family.map(|key| (code, Some(key))),
    }
}

/// O Connect recusa estas ou as atende como aparelho, com menos do que o dono pode.
fn owner_path(path: &[&str]) -> bool {
    matches!(path, ["alcance", "pareamento"] | ["connect", ..])
        || matches!(path, ["peers", rest @ ..] if *rest != ["identificador"])
}

/// O que o Connect recusa ao aparelho (`connect/gate.rs`, `connect/routes.rs` do servidor):
/// só isto espera a pergunta ao endereço salvo.
fn connect_refuses(method: &Method, path: &[&str]) -> bool {
    match path {
        ["alcance", "pareamento"] | ["peers", _, .., "token"] => true,
        ["peers", "app-list"] => method == Method::PUT,
        ["connect"] => method == Method::DELETE,
        ["connect", "link" | "retry"] | ["connect", "devices", "self"] => method == Method::POST,
        // Pelo Connect o aparelho só revoga a si, o que ele aprovou e pedido pendente.
        ["connect", "devices", _] => method == Method::DELETE,
        _ => false,
    }
}

/// Caminho e bilhete de `open_url` (só página de sessão) sobre `route`, com o prefixo de caminho dela.
fn rebase_page_url(route: &Url, open_url: &str) -> Option<Url> {
    let page = Url::parse(open_url).ok()?;
    if !matches!(page.scheme(), "http" | "https") || !page.path().starts_with("/api/sessions/") || !page.path().contains("/pages/") { return None; }
    let mut url = route.clone();
    url.set_path(&format!("{}{}", route.path().trim_end_matches('/'), page.path()));
    url.set_query(page.query());
    url.set_fragment(None);
    Some(url)
}

/// Por que `rebase_page_url` recusou o `open_url`, para o diário: só o caso, nunca o endereço (ele leva o bilhete).
fn page_url_problem(open_url: &str) -> &'static str {
    match Url::parse(open_url) {
        Err(_) => "unparseable",
        Ok(page) if !matches!(page.scheme(), "http" | "https") => "scheme",
        Ok(_) => "path",
    }
}

/// O que fazer com uma resposta de `upload-media`.
#[derive(Debug, PartialEq)]
enum MediaWait { Done(Vec<String>, String), Pending, GiveUp(MediaGap), Retry }

/// `status`: `None` sem resposta (rede, prazo). 4xx é definitivo (sem registro, sem acesso), menos 408 e 429; o resto,
/// e corpo que não se lê, tenta de novo enquanto houver prazo. `done` vazio também é desistência: nada chega ao agente.
fn media_wait(status: Option<u16>, body: Option<&Value>) -> MediaWait {
    match status {
        Some(404) => MediaWait::GiveUp(MediaGap::Unknown),
        Some(code) if (400..500).contains(&code) && code != 408 && code != 429 => MediaWait::GiveUp(MediaGap::Refused(code)),
        Some(code) if (200..300).contains(&code) => match body.and_then(|b| Some((b, b.get("status")?.as_str()?))) {
            Some((body, "done")) => {
                let frames: Vec<String> = body.get("frames").and_then(Value::as_array)
                    .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
                let transcript = body.get("transcript").and_then(Value::as_str).unwrap_or_default().to_owned();
                if frames.is_empty() && transcript.trim().is_empty() { return MediaWait::GiveUp(MediaGap::Empty); }
                MediaWait::Done(frames, transcript)
            }
            Some((_, "pending")) => MediaWait::Pending,
            _ => MediaWait::Retry,
        },
        _ => MediaWait::Retry,
    }
}

fn format_context_tokens(count: u64) -> String {
    if count >= 999_500 {
        let tenths = count.saturating_add(50_000) / 100_000;
        if tenths.is_multiple_of(10) {
            format!("{}M", tenths / 10)
        } else {
            format!("{}.{}M", tenths / 10, tenths % 10)
        }
    } else if count >= 1_000 {
        format!("{}k", count.saturating_add(500) / 1_000)
    } else {
        count.to_string()
    }
}

fn failure_detail(body: Option<Value>, status: u16) -> String {
    body.and_then(|value| value.get("detail").and_then(|detail| match detail {
        Value::String(message) => Some(message.clone()),
        Value::Object(fields) => {
            let msg = fields.get("msg").and_then(Value::as_str).filter(|message| !message.is_empty());
            if let Some(code @ ("session_transfer_source_changed" | "session_transfer_restore_failed")) = fields.get("code").and_then(Value::as_str) {
                return Some(msg.map_or_else(|| code.to_owned(), |msg| format!("{code}: {msg}")));
            }
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("session_transfer_")) {
                if code == "session_transfer_context_budget_exceeded"
                    && let Some(raw_params) = fields.get("params").and_then(Value::as_object)
                    && let (Some(estimated), Some(limit)) = (
                        raw_params.get("estimated").and_then(Value::as_u64),
                        raw_params.get("limit").and_then(Value::as_u64),
                    )
                {
                    let params = std::collections::HashMap::from([
                        ("estimated".to_owned(), format_context_tokens(estimated)),
                        ("limit".to_owned(), format_context_tokens(limit)),
                    ]);
                    if let Some(message) = crate::i18n::tr_web("session_transfer_context_budget_exceeded_detail", &params) {
                        return Some(message);
                    }
                }
                let params = fields.get("params").and_then(Value::as_object).map(|p| p.iter()
                    .filter(|(key, _)| matches!(key.as_str(), "model" | "effort" | "account" | "phase" | "limit" | "estimated"))
                    .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()).unwrap_or_default();
                if let Some(message) = crate::i18n::tr_web(code, &params) { return Some(message); }
            }
            if fields.get("code").and_then(Value::as_str) == Some("share_reach_failed") { return Some(reach_failure_text(reach_stage(fields.get("params")))); }
            // Configurações do servidor e ocultar da lista usam a frase compartilhada, com os parâmetros dela.
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("config_sync_") || code.starts_with("update_channel_")
                || code.starts_with("session_hidden_") || code.starts_with("session_auto_hide_")) {
                let params = fields.get("params").and_then(Value::as_object).map(|p| p.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()).unwrap_or_default();
                if let Some(message) = crate::i18n::tr_web(code, &params) { return Some(message); }
            }
            if let Some(message) = group_text(detail) { return Some(message); }
            // OpenCode: a frase do código e, na falha do serviço dele, o motivo que ele deu atrás dela.
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("opencode_") || *code == "erro_rota_so_opencode")
                && let Some(message) = crate::i18n::tr_web(code, &std::collections::HashMap::new()) {
                let reason = msg.filter(|_| matches!(code, "opencode_service_failed" | "opencode_service_refused" | "opencode_conversation_failed" | "opencode_provider_refused"));
                return Some(match reason { Some(reason) => format!("{message} — {reason}"), None => message });
            }
            // Par externo, botões dos mods, modo noite, abertura de sessão e conta presa: a frase do web pelo código; o `detalhe`
            // de uma recusa e o rótulo do botão vêm nos parâmetros.
            if let Some(code) = fields.get("code").and_then(Value::as_str)
                .filter(|code| code.starts_with("erro_par_") || code.starts_with("erro_mod_") || code.starts_with("erro_night_") || code.starts_with("session_open_")
                    || matches!(*code, "erro_resume_so_claude" | "erro_resume_sem_claude" | "erro_session_id_invalido" | "erro_conta_sem_login" | "erro_sem_conta_destino"
                        | "erro_liberar_sessao" | "erro_liberar_conta")) {
                let params = fields.get("params").and_then(Value::as_object).map(|p| p.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()).unwrap_or_default();
                if let Some(message) = crate::i18n::tr_web(code, &params) { return Some(message); }
            }
            // Abertura e troca de vida da sessão no Rust: a frase do web; etapa interna sem frase própria leva a da família.
            if let Some((key, family)) = fields.get("code").and_then(Value::as_str).and_then(session_life_key) {
                let params = fields.get("params").and_then(Value::as_object).map(|p| p.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()).unwrap_or_default();
                if let Some(message) = crate::i18n::tr_web(key, &params).or_else(|| family.and_then(|f| crate::i18n::tr_web(f, &params))) {
                    return Some(message);
                }
            }
            // Plugins do Claude: a frase pelo código; a recusa da CLI leva a mensagem dela, e sem mensagem fica a frase curta.
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("plugins_")) {
                let message = fields.get("params").and_then(|p| p.get("message")).and_then(Value::as_str).filter(|m| !m.trim().is_empty());
                let key = if code == "plugins_cli_failed" && message.is_none() { "plugins_cli_failed_plain" } else { code };
                let params = std::collections::HashMap::from([("message".to_owned(), message.unwrap_or("").to_owned())]);
                if let Some(text) = crate::i18n::tr_web(key, &params) { return Some(text); }
            }
            // HTML citado aberto como página: a frase do código, no idioma do app.
            if let Some(message) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("file_page_"))
                .and_then(|code| crate::i18n::tr_web(code, &std::collections::HashMap::new())) {
                return Some(message);
            }
            // Exportação da memória recusada: a frase diz qual nota consertar.
            if let Some(code @ "memory_note_unreadable") = fields.get("code").and_then(Value::as_str)
                && let Some(note) = fields.get("params").and_then(|p| p.get("note")).and_then(Value::as_str) {
                return Some(crate::i18n::tr_shared(code, &[("note", note)]));
            }
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("erro_run_code_")) {
                let params = fields.get("params").and_then(Value::as_object).map(|p| p.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()).unwrap_or_default();
                if let Some(message) = crate::i18n::tr_web(code, &params) { return Some(message); }
            }
            // Comando de barra recusado: com mensagens esperando no painel, a frase própria (o motivo cru não explica
            // nada); os outros motivos vão dentro da frase compartilhada, como no web.
            if fields.get("code").and_then(Value::as_str) == Some("erro_comando_nao_executado") {
                let param = |name: &str| fields.get("params").and_then(|p| p.get(name)).and_then(Value::as_str).unwrap_or("").to_owned();
                if param("motivo") == "queue_waiting" { return Some(crate::i18n::tr_shared("command_refused_queue_waiting", &[])); }
                let params = std::collections::HashMap::from([("comando".to_owned(), param("comando")), ("motivo".to_owned(), param("motivo"))]);
                if let Some(message) = crate::i18n::tr_web("erro_comando_nao_executado", &params) { return Some(message); }
            }
            // Pergunta sem identidade, trocada ou ilegível e parada de tarefa recusada: a frase do web no idioma do app,
            // não o `msg` do servidor.
            if let Some(code) = fields.get("code").and_then(Value::as_str)
                .filter(|code| code.starts_with("claude_") || code.starts_with("erro_interacao_") || code.starts_with("erro_parar_")) {
                if let Some(message) = crate::i18n::tr_web(code, &std::collections::HashMap::new()) { return Some(message); }
            }
            // Custos e uso no Rust (503 do dono único): a frase do web pelo código, que já traz o código.
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("costs_") || *code == "internal_info") {
                // `internal_info` é o mesmo código do histórico, com a frase de lá.
                let key = if code == "internal_info" { "history_internal_info" } else { code };
                if let Some(message) = crate::i18n::tr_web(key, &std::collections::HashMap::new()) { return Some(message); }
            }
            // Mensagem direta ao subagente: a frase pelo código, com o `reason` da recusa do Claude Code dentro.
            if let Some(code) = fields.get("code").and_then(Value::as_str).filter(|code| code.starts_with("erro_subagente_")) {
                let reason = fields.get("reason").or_else(|| fields.get("params").and_then(|p| p.get("reason"))).and_then(Value::as_str).or(msg).unwrap_or("");
                let params = std::collections::HashMap::from([("reason".to_owned(), reason.to_owned())]);
                if let Some(message) = crate::i18n::tr_web(code, &params) { return Some(message); }
            }
            // Atalhos do projeto: a frase do web pelo código, com o motivo (`params.detalhe`) dentro; sem a frase, o `msg`.
            if let Some(code @ ("erro_project_shortcuts" | "erro_project_shortcuts_projeto" | "erro_project_shortcuts_arquivo" | "erro_shortcut_pasta")) = fields.get("code").and_then(Value::as_str) {
                let reason = fields.get("params").and_then(|p| p.get("detalhe")).and_then(Value::as_str).or(msg).unwrap_or("");
                let params = std::collections::HashMap::from([("detalhe".to_owned(), reason.to_owned())]);
                if let Some(message) = crate::i18n::tr_web(code, &params) { return Some(message); }
            }
            fields.get("code").and_then(Value::as_str)
                // A busca depende de params.msg; sem transportar parâmetros, conserva a mensagem.
                .filter(|code| (code.starts_with("erro_arq_") && *code != "erro_arq_busca_falhou") || code.starts_with("erro_git_folder_")
                    || code.starts_with("erro_convite_") || *code == "erro_fora_do_convite")
                .or(msg)
                .or_else(|| fields.get("code").and_then(Value::as_str)).map(str::to_owned)
        }
        // Recusa de validação (422): uma lista de `{msg}`, uma por campo.
        Value::Array(items) => Some(items.iter().filter_map(|item| item.get("msg").and_then(Value::as_str)).collect::<Vec<_>>().join("; "))
            .filter(|message| !message.is_empty()),
        _ => None,
    })).unwrap_or_else(|| format!("HTTP {status}"))
}

impl Api {
    pub fn new(address: &str, token: &str) -> Result<Self, Failure> {
        let mut base = Url::parse(address.trim()).map_err(|_| Failure::local("invalid_url"))?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none()
            || !base.username().is_empty() || base.password().is_some() || base.query().is_some() || base.fragment().is_some() {
            return Err(Failure::local("invalid_url"));
        }
        if !base.path().ends_with('/') { base.set_path(&format!("{}/", base.path())); }
        let client = Authed { owner: bearer_client(token)?, identity: base.as_str().to_owned() };
        let plain = Client::builder().connect_timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::limited(3))
            .build().map_err(|_| Failure::local("network_error"))?;
        Ok(Self { client, plain, photo: orgs::photo_client()?, base, token: token.trim().to_owned() })
    }

    /// O endereço salvo, mesmo quando os pedidos vão pela rede local (`route`).
    pub fn identity(&self) -> String { self.base.as_str().to_owned() }

    pub(crate) fn identity_str(&self) -> &str { self.base.as_str() }

    /// Mesmo endereço e mesmo token, sem expor o token a quem compara.
    pub fn same_credential(&self, other: &Api) -> bool { self.base == other.base && self.token == other.token }

    pub fn endpoint(&self, session: Option<&str>, action: Option<&str>) -> Url {
        let mut url = self.route();
        let mut parts = url.path_segments_mut().expect("validated HTTP base");
        parts.pop_if_empty().push("api").push("sessions");
        if let Some(name) = session { parts.push(name); }
        if let Some(action) = action { parts.push(action); }
        drop(parts);
        url
    }

    async fn checked(&self, response: Response, post: bool) -> Result<Response, Failure> {
        self.checked_as(response, post, if post { "POST" } else { "GET" }).await
    }

    /// `method` só rotula a falha guardada para o relatório de diagnóstico.
    async fn checked_as(&self, response: Response, post: bool, method: &str) -> Result<Response, Failure> {
        checked_response(response, post, method, Some(self.base.as_str()), Some(self)).await
    }

    pub async fn sessions(&self) -> Result<Vec<SessionInfo>, Failure> {
        const LIST: &str = "GET /api/sessions";
        let r = self.client.get(self.endpoint(None, None)).timeout(Duration::from_secs(15)).send_by(self).await
            .map_err(|_| { diary::list_failed(self, LIST, "conexao"); Failure::transport(false) })?;
        let r = self.checked(r, false).await
            .inspect_err(|failure| if let Some(status) = failure.status { diary::list_failed(self, LIST, &status.to_string()) })?;
        let sessions = r.json::<Value>().await.ok().and_then(|list| dto::read_sessions(&list))
            .ok_or_else(|| { diary::list_failed(self, LIST, "json_invalido"); Failure::local("invalid_response") })?;
        if sessions.iter().any(|s| s.unread.is_some()) { diary::list_failed(self, LIST, "campo_ilegivel"); }
        Ok(sessions)
    }

    pub async fn history(&self, name: &str, limit: usize, etag: Option<&str>) -> Result<History, Failure> {
        self.history_inner(name, limit, etag, false).await
    }

    /// Leitura que só olha (o hover, a conversa da bancada): `no_reopen=1` nunca acorda sessão adormecida nem dispara reabertura.
    pub async fn history_quiet(&self, name: &str, limit: usize, etag: Option<&str>) -> Result<History, Failure> {
        self.history_inner(name, limit, etag, true).await
    }

    async fn history_inner(&self, name: &str, limit: usize, etag: Option<&str>, no_reopen: bool) -> Result<History, Failure> {
        let mut url = self.endpoint(Some(name), Some("history"));
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("limit", &limit.to_string());
            if no_reopen { pairs.append_pair("no_reopen", "1"); }
        }
        let mut req = self.client.get(url).timeout(Duration::from_secs(30));
        if let Some(tag) = etag { req = req.header(header::IF_NONE_MATCH, tag); }
        let r = self.checked(req.send_by(self).await.map_err(|_| Failure::transport(false))?, false).await?;
        if !no_reopen { open_trace(|| format!("history headers {}", r.status().as_u16())); }
        if r.status() == StatusCode::NOT_MODIFIED { return Ok(History { events: None, etag: etag.map(str::to_owned) }); }
        let etag = r.headers().get(header::ETAG).and_then(|h| h.to_str().ok()).map(str::to_owned);
        let body = r.bytes().await.map_err(|_| Failure::local("invalid_response"))?;
        if !no_reopen { open_trace(|| format!("history body {} bytes", body.len())); }
        // Item a item só depois da falha: o histórico inteiro lido direto não monta a árvore de valores.
        let events: Vec<ChatEvent> = serde_json::from_slice(&body)
            .or_else(|_| serde_json::from_slice::<Value>(&body).ok().and_then(|list| dto::read_events(&list)).ok_or_else(|| Failure::local("invalid_response")))?;
        if !no_reopen { open_trace(|| format!("history parsed {} events", events.len())); }
        Ok(History { events: Some(events), etag })
    }

    pub async fn send(&self, name: &str, text: &str) -> Result<Delivery, Failure> {
        self.send_input(name, json!({"text": text, "steer": false}), "person").await
    }

    pub(crate) async fn send_automatic(&self, name: &str, text: &str) -> Result<Delivery, Failure> {
        self.send_input(name, json!({"text": text, "steer": false}), "hangar").await
    }

    /// A orientação pertence à entrada deste pedido, sem promover mensagens que já esperavam.
    pub async fn send_direct(&self, name: &str, text: &str) -> Result<Delivery, Failure> {
        self.send_input(name, json!({"text": text, "steer": true}), "person").await
    }

    // Texto vai direto ao turno em voo (Codex, sem terminal); a resposta não traz `delivered`.
    pub async fn steer_text(&self, name: &str, text: &str) -> Result<Delivery, Failure> {
        let mut req = self.client.post(self.endpoint(Some(name), Some("steer")));
        if !text.trim().is_empty() { req = with_source(req, "person"); }
        let r = req.json(&json!({"text": text})).timeout(Duration::from_secs(60))
            .send_by(self).await.map_err(|_| Failure::transport(true))?;
        let value: Value = self.checked(r, true).await?.json().await.map_err(|_| Failure::transport(true))?;
        if value.get("ok").and_then(Value::as_bool) != Some(true) { return Err(Failure::transport(true)); }
        Ok(Delivery { ok: true, delivered: true, consumed: value["consumed"] == true, ..Default::default() })
    }

    /// "Na conversa". Servidor anterior recusa o campo antes de gravar: a mensagem vai pela fila comum. Outro 422 é
    /// recusa de verdade e volta como erro, sem trocar o modo calado.
    pub async fn send_conversation(&self, name: &str, text: &str) -> Result<Delivery, Failure> {
        let r = self.post_input(name, &json!({"text": text, "delivery": "conversation"}), "person").await?;
        if r.status() == StatusCode::UNPROCESSABLE_ENTITY {
            let url = r.url().clone();
            // O diário só recebe a recusa de verdade: a do servidor anterior é a volta esperada à fila comum.
            let (body, failure) = failed_response(r, true, "POST", Some(self.base.as_str()), None).await;
            if rejects_delivery_field(body.as_ref()) {
                return self.send(name, text).await.map(|delivery| Delivery { conversation: Some(false), ..delivery });
            }
            diary::http_failure(self, "POST", &url, 422, failure.code.as_deref());
            return Err(settle_input_refusal(failure));
        }
        self.delivery(r).await
    }

    pub async fn send_decided(&self, name: &str, text: &str, task: &str, message: &str) -> Result<Delivery, Failure> {
        self.send_input(name, json!({"text": text, "jev_task": task, "jev_message": message}), "person").await
    }

    async fn send_input(&self, name: &str, body: Value, source: &'static str) -> Result<Delivery, Failure> {
        let r = self.post_input(name, &body, source).await?;
        self.delivery(r).await
    }

    async fn post_input(&self, name: &str, body: &Value, source: &'static str) -> Result<Response, Failure> {
        with_source(self.client.post(self.endpoint(Some(name), Some("input"))), source)
            .json(body).timeout(Duration::from_secs(60))
            .send_by(self).await.map_err(|e| if input_not_sent(&e) { Failure::not_sent() } else { Failure::transport(true) })
    }

    async fn delivery(&self, r: Response) -> Result<Delivery, Failure> {
        let delivery: Delivery = self.checked(r, true).await.map_err(settle_input_refusal)?
            .json().await.map_err(|_| Failure::transport(true))?;
        if !delivery.ok { return Err(Failure::transport(true)); }
        Ok(delivery)
    }

    pub async fn commands(&self, name: &str) -> Result<Vec<CommandInfo>, Failure> {
        let r = self.client.get(self.endpoint(Some(name), Some("commands"))).timeout(Duration::from_secs(30))
            .send_by(self).await.map_err(|_| Failure::transport(false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    /// As etapas que o Computer Use gravou para a chamada `id`, em ordem; vazio quando não há arquivo.
    pub async fn tool_progress(&self, name: &str, id: &str) -> Result<Vec<hangar_api::computer_use::ComputerStep>, Failure> {
        let mut url = self.endpoint(Some(name), Some("tool-progress"));
        url.path_segments_mut().expect("validated HTTP base").push(id);
        let r = self.client.get(url).timeout(Duration::from_secs(10)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    /// A lista do `/` da conversa que ainda vai nascer: Claude, na pasta e conta escolhidas (sem elas, as da conta padrão).
    pub async fn new_chat_commands(&self, cwd: Option<&str>, config_dir: Option<&str>, headless: bool) -> Result<Vec<CommandInfo>, Failure> {
        let mut query = Vec::new();
        if let Some(cwd) = cwd { query.push(("cwd", cwd)); }
        if let Some(config) = config_dir { query.push(("config_dir", config)); }
        if headless { query.push(("headless", "1")); }
        let r = self.client.get(self.server_url(&["claude", "commands"], &query)).timeout(Duration::from_secs(30))
            .send_by(self).await.map_err(|_| Failure::transport(false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    /// POST com corpo cru numa rota do servidor (evidência do Mission Control). Queda depois de mandar é incerteza.
    pub async fn server_upload(&self, path: &[&str], query: &[(&str, &str)], bytes: Vec<u8>) -> Result<Value, Failure> {
        let r = self.client.post(self.server_target(&Method::POST, path, query).await).header(header::CONTENT_TYPE, "application/octet-stream")
            .body(bytes).timeout(Duration::from_secs(UPLOAD_SECONDS)).send_by(self).await.map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::transport(true))
    }

    // Corpo cru, sem multipart. Queda depois de mandar é incerteza: o arquivo pode ter sido salvo.
    // Vídeo vai com `media=later`: o servidor responde assim que grava, e quadros e fala chegam por `upload-media`.
    // Sem isso, um vídeo longo passava do prazo do envio ainda no ffmpeg e o anexo parecia perdido.
    pub async fn upload(&self, name: &str, filename: &str, mime: &str, bytes: Vec<u8>) -> Result<Uploaded, Failure> {
        self.upload_with_progress(name, filename, mime, bytes, |_, _| {}).await
    }

    /// O mesmo envio com o progresso: `report(enviado, total)` a cada pedaço que sai, no máximo 10 vezes por segundo.
    pub async fn upload_with_progress(&self, name: &str, filename: &str, mime: &str, bytes: Vec<u8>,
        report: impl FnMut(u64, u64) + Send + 'static) -> Result<Uploaded, Failure> {
        #[derive(serde::Deserialize)]
        struct Reply { #[serde(flatten)] uploaded: Uploaded, #[serde(default)] media_id: Option<String> }
        let mut url = self.endpoint(Some(name), Some("upload"));
        if crate::audio::is_video(filename) { url.query_pairs_mut().append_pair("media", "later"); }
        let reply: Reply = self.post_upload(url, filename, mime, bytes, report).await?;
        let mut uploaded = reply.uploaded;
        if let Some(id) = reply.media_id.filter(|id| !id.is_empty()) {
            match self.upload_media(name, &id).await {
                Ok((frames, transcript)) => {
                    uploaded.frames = frames;
                    uploaded.transcript = Some(transcript);
                }
                Err(gap) => {
                    crate::log_line(&format!("upload: vídeo de {name} segue sem quadros nem fala ({})", gap.code()));
                    uploaded.note = Some(gap);
                }
            }
        }
        Ok(uploaded)
    }

    /// Quadros e fala de um vídeo subido com `media=later`. `Err`: não vêm, e por quê; quem chama segue só com o
    /// vídeo, como quando a transcrição falha, e mostra o motivo. O prazo conta só o tempo sem resposta: `pending` o
    /// renova, porque a fila de vídeos do servidor é uma por vez.
    async fn upload_media(&self, name: &str, id: &str) -> Result<(Vec<String>, String), MediaGap> {
        // O servidor segura cada pedido até ~45 s esperando a mídia: o pedido tem de durar mais que isso.
        self.upload_media_within(name, id, Duration::from_secs(180), Duration::from_secs(50)).await
    }

    /// O prazo geral só é conferido entre pedidos: cortar um pedido pelo que sobra dele desistiria de uma resposta
    /// que o servidor ainda ia dar dentro da espera dele.
    async fn upload_media_within(&self, name: &str, id: &str, unanswered: Duration, request: Duration) -> Result<(Vec<String>, String), MediaGap> {
        // Relógio do tokio: o mesmo tempo em execução real, e o teste o avança sem esperar.
        let mut deadline = tokio::time::Instant::now() + unanswered;
        loop {
            if tokio::time::Instant::now() >= deadline { return Err(MediaGap::Timeout); }
            let mut url = self.endpoint(Some(name), Some("upload-media"));
            url.query_pairs_mut().append_pair("id", id);
            let (status, body) = match self.client.get(url).timeout(request).send_by(self).await {
                Ok(r) => { let status = r.status().as_u16(); (Some(status), r.json::<Value>().await.ok()) }
                Err(_) => (None, None),
            };
            match media_wait(status, body.as_ref()) {
                MediaWait::Done(frames, transcript) => return Ok((frames, transcript)),
                MediaWait::Pending => { deadline = tokio::time::Instant::now() + unanswered; }
                MediaWait::GiveUp(gap) => return Err(gap),
                MediaWait::Retry => {
                    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
                    tokio::time::sleep(left.min(Duration::from_secs(2))).await;
                }
            }
        }
    }

    /// Anexo do compositor do Assistente no cofre dele: o servidor devolve só o nome guardado (`{"file"}`), que vai em
    /// `path` e depois na lista de anexos da mensagem. Queda depois de mandar é incerteza, como no anexo da sessão.
    pub async fn assistant_upload(&self, filename: &str, bytes: Vec<u8>, report: impl FnMut(u64, u64) + Send + 'static) -> Result<Uploaded, Failure> {
        #[derive(serde::Deserialize)]
        struct Reply { file: String }
        let url = self.server_target(&Method::POST, &["assistant", "uploads"], &[]).await;
        let reply: Reply = self.post_upload(url, filename, crate::composer::mime_for(filename), bytes, report).await?;
        Ok(Uploaded { path: reply.file, ..Uploaded::default() })
    }

    /// O corpo cru de um anexo para `url`, com o progresso, e a resposta lida em `T`. Queda depois de mandar é incerteza:
    /// o arquivo pode ter sido salvo.
    async fn post_upload<T: serde::de::DeserializeOwned>(&self, url: Url, filename: &str, mime: &str, bytes: Vec<u8>,
        report: impl FnMut(u64, u64) + Send + 'static) -> Result<T, Failure> {
        let total = bytes.len() as u64;
        let r = self.client.post(url)
            .header(header::CONTENT_TYPE, mime)
            .header("X-Filename", crate::composer::encode_component(if filename.is_empty() { "arquivo" } else { filename }))
            // Corpo em pedaços para contar o que sai; o tamanho declarado mantém o envio sem `chunked`, como antes.
            .header(header::CONTENT_LENGTH, total)
            .body(reqwest::Body::wrap_stream(download::counted_chunks(bytes, report))).timeout(Duration::from_secs(UPLOAD_SECONDS))
            .send_by(self).await.map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::transport(true))
    }

    /// Áudio do ditado nos anexos (`?audio_only=1`): o backend não trata como vídeo (quadros e transcrição de fala).
    pub async fn upload_audio(&self, name: &str, filename: &str, bytes: Vec<u8>) -> Result<Uploaded, Failure> {
        let mut url = self.endpoint(Some(name), Some("upload"));
        url.query_pairs_mut().append_pair("audio_only", "1");
        let r = self.client.post(url)
            .header(header::CONTENT_TYPE, crate::composer::mime_for(filename))
            .header("X-Filename", crate::composer::encode_component(filename))
            // 30 min de ditado dão ~58 MB: em 180 s só passariam acima de ~2,6 Mbit/s, abaixo de uma VPN em relay.
            .body(bytes).timeout(Duration::from_secs(600))
            .send_by(self).await.map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::transport(true))
    }

    /// Sem `name` (nova conversa, antes de a sessão existir) só transcreve, sem guardar o áudio numa sessão.
    pub async fn transcribe(&self, name: Option<&str>, filename: &str, bytes: Vec<u8>, clean: bool, style: Option<&str>) -> Result<Value, Failure> {
        if bytes.len() as u64 > MAX_BYTES { return Err(Failure::local("attach_too_big")); }
        let filename = if filename.is_empty() { "audio.wav" } else { filename };
        let request = self.client.post(self.transcribe_url(name, None, clean, style))
            .header(header::CONTENT_TYPE, crate::composer::mime_for(filename))
            .header("X-Filename", crate::composer::encode_component(filename))
            .body(bytes);
        self.transcribed(request).await
    }

    /// Transcreve um áudio que já está nos anexos da sessão (`?arquivo=`, nome solto ou o caminho que o servidor
    /// devolveu): corpo vazio, nada é salvo de novo.
    pub async fn transcribe_saved(&self, name: &str, filename: &str, clean: bool, style: Option<&str>) -> Result<Value, Failure> {
        self.transcribed(self.client.post(self.transcribe_url(Some(name), Some(filename), clean, style))).await
    }

    pub async fn dictate(&self,name:Option<&str>,filename:&str,bytes:Vec<u8>,style:Option<&str>,options:&DictationOptions)->Result<Value,Failure> {
        if bytes.len() as u64>MAX_BYTES{return Err(Failure::local("attach_too_big"));}
        let request=self.client.post(self.transcribe_url_with_options(name,None,true,style,options))
            .header(header::CONTENT_TYPE,crate::composer::mime_for(filename)).header("X-Filename",crate::composer::encode_component(filename)).body(bytes);
        self.transcribed(request).await
    }

    /// Pedaço do ditado em curso: só a transcrição (`limpar=0`), sem sessão nem anexo; o texto juntado é organizado no
    /// fim. Teto curto: um pedaço tem segundos de fala, e o que trava volta ao caminho do arquivo inteiro.
    pub async fn transcribe_piece(&self, wav: Vec<u8>) -> Result<Value, Failure> {
        let r = self.client.post(self.transcribe_url(None, None, false, None))
            .header(header::CONTENT_TYPE, "audio/wav").header("X-Filename", "ditado.wav").body(wav)
            .timeout(Duration::from_secs(60)).send_by(self).await.map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    pub async fn dictate_saved(&self,name:&str,filename:&str,style:Option<&str>,options:&DictationOptions)->Result<Value,Failure> {
        self.transcribed(self.client.post(self.transcribe_url_with_options(Some(name),Some(filename),true,style,options))).await
    }

    pub async fn dictation_models(&self,session:&str,fresh:bool)->Result<Value,Failure> {
        let response=self.client.get(self.server_url(&["dictation","models"],&[("session",session),("fresh",if fresh{"true"}else{"false"})]))
            .timeout(Duration::from_secs(60)).send_by(self).await.map_err(|_|Failure::transport(false))?;
        self.checked(response,false).await?.json().await.map_err(|_|Failure::local("invalid_response"))
    }

    pub async fn test_transcription_provider(&self, id: &str, filename: &str, bytes: Vec<u8>) -> Result<Value, Failure> {
        if bytes.len() as u64 > MAX_BYTES { return Err(Failure::local("attach_too_big")); }
        self.transcribed(self.client.post(self.server_url(&["transcription", "providers", id, "test"], &[]))
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header("X-Filename", crate::composer::encode_component(filename)).body(bytes)).await
    }

    fn transcribe_url(&self, name: Option<&str>, saved: Option<&str>, clean: bool, style: Option<&str>) -> Url {
        self.transcribe_url_with_options(name,saved,clean,style,&DictationOptions::default())
    }

    fn transcribe_url_with_options(&self,name:Option<&str>,saved:Option<&str>,clean:bool,style:Option<&str>,options:&DictationOptions)->Url {
        let mut url = match name {
            Some(name) => self.endpoint(Some(name), Some("transcribe")),
            None => self.server_url(&["dictation", "transcribe"], &[]),
        };
        let organize=clean&&options.rust_capable;
        url.query_pairs_mut().append_pair("limpar",if organize{"1"}else{"0"});
        if clean {
            url.query_pairs_mut().append_pair("organization_mode",&options.mode);
            if options.mode!="none" {
                url.query_pairs_mut().append_pair("include_recent_messages",if options.include_recent_messages{"true"}else{"false"});
                if let Some(style)=style.filter(|style|organize&&!style.is_empty()){url.query_pairs_mut().append_pair("estilo",style);}
                if let Some(model)=&options.model {url.query_pairs_mut().append_pair("organization_model",model);}
            }
            if let Some(generation)=&options.generation {url.query_pairs_mut().append_pair("generation",generation);}
            if let Some(account)=&options.account {url.query_pairs_mut().append_pair("organization_account",account);}
        }
        if let Some(file) = saved { url.query_pairs_mut().append_pair("arquivo", file); }
        url
    }

    async fn transcribed(&self, request: reqwest::RequestBuilder) -> Result<Value, Failure> {
        // Cobre o ditado mais longo (30 min de áudio) mais a organização: o servidor responde só no fim.
        let r = request.timeout(Duration::from_secs(35 * 60)).send_by(self).await.map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    pub async fn uploads(&self, name: &str) -> Result<Vec<UploadFile>, Failure> {
        #[derive(serde::Deserialize)]
        struct Listing { #[serde(default)] files: Vec<UploadFile> }
        let r = self.client.get(self.endpoint(Some(name), Some("uploads"))).timeout(Duration::from_secs(30))
            .send_by(self).await.map_err(|_| Failure::transport(false))?;
        let listing: Listing = self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))?;
        Ok(listing.files)
    }

    /// O servidor da sessão entrega `path` pela rota de arquivo (a regra dela: citado na conversa e fora do `.git`).
    /// Só os cabeçalhos: a resposta é largada antes do corpo.
    pub async fn file_allowed(&self, name: &str, path: &str) -> Result<(), Failure> {
        self.open_source(name, &Source::Cited(path.to_owned()), None).await.map(drop)
    }

    // Bytes de um anexo: do cofre, de caminho citado ou de imagem do transcript, autenticados; remoto, sem token.
    pub async fn fetch(&self, name: &str, source: &Source) -> Result<Vec<u8>, Failure> { self.fetch_sized(name, source, None).await }

    /// `width`: a miniatura que o servidor reduz (`?w=`, lado menor), só nas rotas de anexo e de arquivo; o servidor
    /// manda o original quando não é imagem que ele reduz ou quando ela já é menor. Vai para a memória, por isso o teto
    /// de `MAX_BYTES`; o arquivo para guardar vai por `download`, direto ao disco.
    pub async fn fetch_sized(&self, name: &str, source: &Source, width: Option<u32>) -> Result<Vec<u8>, Failure> {
        if let Source::Memory(_, bytes) = source { return Ok(bytes.0.to_vec()); }
        // Prazo total além do de silêncio: quem pede para a memória segura uma vaga da prévia, e resposta que pinga um
        // bloco antes de cada silêncio a seguraria para sempre.
        tokio::time::timeout(Duration::from_secs(UPLOAD_SECONDS), async {
            let r = self.open_source(name, source, width).await?;
            if r.content_length().is_some_and(|n| n > MAX_BYTES) { return Err(Failure::local("attach_too_big")); }
            // Resposta sem tamanho declarado para no teto enquanto chega.
            let mut body = Vec::new();
            let mut chunks = std::pin::pin!(r.bytes_stream());
            while let Some(chunk) = download::next_chunk(&mut chunks, download::IDLE).await? {
                body.extend_from_slice(&chunk);
                if body.len() as u64 > MAX_BYTES { return Err(Failure::local("attach_too_big")); }
            }
            Ok(body)
        }).await.map_err(|_| Failure::transport(false))?
    }

    /// Baixa o arquivo direto em `target`, passando por `<target>.part`, sem teto de tamanho e sem prazo total: só o de
    /// silêncio (`download::IDLE`). `report(feito, total)` recebe o progresso no máximo 10 vezes por segundo; o total é o
    /// `Content-Length`, quando veio. `None`: veio vazio e nada foi gravado. Abortar a tarefa apaga o `.part`.
    pub async fn download(&self, name: &str, source: &Source, target: std::path::PathBuf, report: impl FnMut(u64, Option<u64>))
        -> Result<Option<std::path::PathBuf>, download::DownloadError> {
        if let Source::Memory(_, bytes) = source { return download::write_bytes(target, &bytes.0, report).await; }
        let r = self.open_source(name, source, None).await?;
        let total = r.content_length();
        let mut reporter = download::Reporter::new(report);
        let mut chunks = std::pin::pin!(r.bytes_stream());
        // O `.part` só nasce com o primeiro pedaço: resposta vazia não deixa arquivo.
        let mut writer: Option<download::PartWriter> = None;
        while let Some(chunk) = download::next_chunk(&mut chunks, download::IDLE).await? {
            if chunk.is_empty() { continue; }
            if writer.is_none() { writer = Some(download::PartWriter::create(target.clone()).await?); }
            let part = writer.as_mut().expect("created above");
            part.write(&chunk).await?;
            reporter.step(part.written(), total);
        }
        match writer { Some(part) => part.finish().await.map(Some), None => Ok(None) }
    }

    /// A resposta já conferida de um anexo. Até os cabeçalhos o prazo é o longo (`HEADERS_SECONDS`); o de silêncio
    /// (`download::IDLE`) vale só entre os pedaços do corpo.
    async fn open_source(&self, name: &str, source: &Source, width: Option<u32>) -> Result<Response, Failure> {
        let mut url = self.endpoint(Some(name), None);
        let mut remote = false;
        let width = width.map(|w| w.to_string());
        match source {
            Source::Upload(file) => {
                url.path_segments_mut().expect("validated HTTP base").extend(["uploads", file]);
                if let Some(w) = &width { url.query_pairs_mut().append_pair("w", w); }
            }
            Source::Cited(path) | Source::Workspace(path) => {
                url.path_segments_mut().expect("validated HTTP base").push("file");
                url.query_pairs_mut().append_pair("path", path);
                if matches!(source, Source::Workspace(_)) { url.query_pairs_mut().append_pair("root", "1"); }
                if let Some(w) = &width { url.query_pairs_mut().append_pair("w", w); }
            }
            Source::Transcript(id, index) => { url.path_segments_mut().expect("validated HTTP base").extend(["transcript-image", id, &index.to_string()]); }
            Source::Assistant(file) => {
                url = self.server_url(&["assistant", "uploads", file], &[]);
                if let Some(w) = &width { url.query_pairs_mut().append_pair("w", w); }
            }
            Source::Remote(address) => {
                url = Url::parse(address).ok().filter(|url| matches!(url.scheme(), "http" | "https")).ok_or_else(|| Failure::local("invalid_url"))?;
                remote = true;
            }
            // Quem chama já respondeu com os bytes que tem.
            Source::Memory(..) => return Err(Failure::local("invalid_url")),
        }
        let request = if remote { self.plain.get(url) } else { self.client.get(url) };
        download::within(Duration::from_secs(HEADERS_SECONDS), async {
            // Mídia de terceiros (`plain`) não é pedido ao servidor: fica fora do diário dele.
            let r = (if remote { request.send().await } else { request.send_by(self).await }).map_err(|_| Failure::transport(false))?;
            // Erro de terceiro não tem o corpo lido: nem memória, nem texto escolhido por ele na tela.
            if remote && !r.status().is_success() {
                let status = r.status().as_u16();
                return Err(Failure { status: Some(status), detail: failure_detail(None, status), retry_after: None, uncertain: false, code: None });
            }
            self.checked(r, false).await
        }).await?
    }

    /// Endereço e credencial para um player que busca sozinho, por faixas (Range): a mesma rota do `fetch`, pela rede
    /// local quando ela venceu, e o token separado para ir no cabeçalho, nunca na URL. `None`: anexo sem rota de
    /// arquivo, ou endereço do Connect sem credencial de aparelho, onde a senha do dono nunca vai.
    pub fn media_url(&self, name: &str, source: &Source) -> Option<(String, String)> {
        let mut url = self.endpoint(Some(name), None);
        match source {
            Source::Upload(file) => { url.path_segments_mut().ok()?.extend(["uploads", file]); }
            Source::Cited(path) | Source::Workspace(path) => {
                url.path_segments_mut().ok()?.push("file");
                url.query_pairs_mut().append_pair("path", path);
                if matches!(source, Source::Workspace(_)) { url.query_pairs_mut().append_pair("root", "1"); }
            }
            Source::Assistant(file) => url = self.server_url(&["assistant", "uploads", file], &[]),
            Source::Transcript(..) | Source::Remote(_) | Source::Memory(..) => return None,
        }
        let token = self.socket_token(&url, &self.token)?;
        Some((url.to_string(), token))
    }

    /// Página publicada: sem `extra` é a casca isolada (com `raw=1`, o HTML cru); `["shot"]` é a imagem. O 404 diz
    /// pelo `code` se a página expirou (`erro_pagina_expirou`) ou se o servidor não tem imagem (`erro_pagina_sem_imagem`).
    pub async fn page(&self, name: &str, id: &str, extra: &[&str], query: &[(&str, &str)]) -> Result<Vec<u8>, Failure> {
        let mut url = self.endpoint(Some(name), Some("pages"));
        url.path_segments_mut().expect("validated HTTP base").push(id).extend(extra);
        if !query.is_empty() { url.query_pairs_mut().extend_pairs(query); }
        let r = self.client.get(url).timeout(Duration::from_secs(30)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        Ok(self.checked(r, false).await?.bytes().await.map_err(|_| Failure::transport(false))?.to_vec())
    }

    /// Página isolada do HTML citado (`file/page`, mesma autorização do `/file`): devolve o endereço com o bilhete dela, que
    /// só abre essa página. O bilhete só abre pela porta do dono: sem caminho até ela, nem depois de perguntar ao salvo, o
    /// pedido não sai pelo Connect. O token do dono nunca entra na URL.
    pub async fn request_page(&self, session: &str, path: &str) -> Result<String, Failure> {
        route::reach_owner(self).await;
        // O pedido sai pela mesma porta que a consulta confirmou, nunca pela rota em uso (que pode ser o Connect).
        let Some(base) = route::owner_port_base(self) else { return Err(Failure::local("connection_failed")) };
        let mut url = base.clone();
        url.path_segments_mut().expect("validated HTTP base").pop_if_empty().extend(["api", "sessions", session, "file", "page"]);
        let body = self.send_to(Method::POST, url, Some(json!({"path": path})), 30, None).await?;
        let Some(open_url) = body["open_url"].as_str() else {
            crate::log_line("página: resposta de file/page sem open_url");
            return Err(Failure::local("invalid_response"));
        };
        // O servidor monta o endereço com o que ele escuta. Sobre a base do POST: a rota pode ter voltado ao Connect
        // enquanto ele corria, e o bilhete só abre na porta que o criou.
        rebase_page_url(&base, open_url).map(|url| url.to_string()).ok_or_else(|| {
            crate::log_line(&format!("página: open_url recusado ({})", page_url_problem(open_url)));
            Failure::local("invalid_response")
        })
    }

    /// Diagrama desenhado pelo servidor (`POST /api/mermaid`). Só 503, rede e prazo podem passar numa nova tentativa.
    pub async fn mermaid(&self, source: &str, dark: bool, width: u32) -> MermaidReply {
        let url = self.server_url(&["mermaid"], &[]);
        let body = json!({"source": source, "theme": if dark { "dark" } else { "light" }, "width": width});
        let lost = |e: reqwest::Error| MermaidReply::Unavailable(if e.is_timeout() { MermaidRetry::Timeout } else { MermaidRetry::Offline });
        let r = match self.client.post(url).json(&body).timeout(Duration::from_secs(30)).send_by(self).await { Ok(r) => r, Err(e) => return lost(e) };
        let status = r.status();
        if status.is_success() {
            let size = |name: &str| r.headers().get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v > 0.);
            let (Some(width), Some(height)) = (size("x-hangar-css-width"), size("x-hangar-css-height")) else {
                return MermaidReply::Refused(MermaidRefusal::Other);
            };
            return match r.bytes().await {
                Ok(png) if !png.is_empty() => MermaidReply::Image { png: png.to_vec(), width, height },
                Ok(_) => MermaidReply::Refused(MermaidRefusal::Other),
                Err(e) => lost(e),
            };
        }
        let message = r.json::<Value>().await.ok().and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default().chars().take(500).collect::<String>();
        mermaid_failure(status.as_u16(), message)
    }

    pub async fn interrupt(&self, name: &str, clear: bool) -> Result<(), Failure> {
        let mut url = self.endpoint(Some(name), Some("interrupt"));
        url.query_pairs_mut().append_pair("clear", if clear { "true" } else { "false" });
        let r = self.client.post(url).timeout(Duration::from_secs(15)).send_by(self).await.map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?;
        Ok(())
    }

    // Mutação sem retry: timeout ou queda depois de enviar vira incerteza, nunca repetição.
    pub async fn act(&self, name: &str, path: &[&str], body: Option<Value>, delete: bool, seconds: u64) -> Result<Value, Failure> {
        self.request(name, if delete { Method::DELETE } else { Method::POST }, path, None, body, seconds).await
    }

    /// Pedido na rota da sessão com método e consulta próprios; o `act` é o caso `POST`/`DELETE` sem consulta.
    pub async fn request(&self, name: &str, method: Method, path: &[&str], query: Option<(&str, &str)>, body: Option<Value>, seconds: u64)
        -> Result<Value, Failure> {
        self.request_query(name, method, path, query.as_slice(), body, seconds).await
    }

    pub async fn request_query(&self, name: &str, method: Method, path: &[&str], query: &[(&str, &str)], body: Option<Value>, seconds: u64)
        -> Result<Value, Failure> {
        let mut url = self.endpoint(Some(name), None);
        url.path_segments_mut().expect("validated HTTP base").extend(path);
        if !query.is_empty() { url.query_pairs_mut().extend_pairs(query); }
        let label = method.clone();
        let mut req = self.client.request(method, url);
        if label == Method::POST && path == ["answer"] { req = with_source(req, "person"); }
        if let Some(body) = body { req = req.json(&body); }
        let r = req.timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|e| Failure::lost(label.as_str(), &e, true))?;
        let r = self.checked_as(r, true, label.as_str()).await?;
        r.json().await.map_err(|_| Failure::transport(true))
    }

    /// Junta `name` e `peers` num grupo (funde os grupos de todos). 409 = o grupo já tem outra tarefa; `replace_task` troca.
    pub async fn pair(&self, name: &str, peers: &[String], task: &str, replace_task: bool) -> Result<PairResult, Failure> {
        let body = json!({"peers": peers, "task": task, "replace_task": replace_task});
        self.act(name, &["pair"], Some(body), false, 60).await.map(|value| PairResult::from_value(&value))
    }

    /// Grava a etiqueta do grupo de `name` (`group_tag_body`); o servidor dessa sessão leva até a dona, por isso o prazo
    /// cobre a ida. `Ok(None)` = servidor sem a rota (404 sem código ou 405): a máquina precisa atualizar.
    pub async fn set_group_tag(&self, name: &str, body: Value) -> Result<Option<Value>, Failure> {
        match self.request(name, Method::PUT, &["pair", "tag"], None, Some(body), 30).await {
            Ok(value) => Ok(Some(value)),
            Err(error) if route_missing(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// `name` sai do grupo; os outros seguem juntos.
    pub async fn unpair(&self, name: &str) -> Result<PairResult, Failure> {
        self.act(name, &["pair"], None, true, 60).await.map(|value| PairResult::from_value(&value))
    }

    pub async fn share_create(&self, name: &str) -> Result<ShareCreated, ShareFailure> {
        self.post_with_prerequisites(name, "share", None).await
    }

    /// Mesmo túnel e mesmos pré-requisitos do compartilhamento: o 409 devolve o que falta.
    pub async fn create_pair_invite(&self, name: &str, level: PairLevel) -> Result<PairInvite, ShareFailure> {
        self.post_with_prerequisites(name, "pair-invite", Some(json!({"level": level.wire()}))).await
    }

    /// `level`: o que quem convidou terá aqui.
    pub async fn accept_pair(&self, name: &str, link: &str, level: PairLevel) -> Result<PairAccepted, ShareFailure> {
        self.post_with_prerequisites(name, "pair-accept", Some(json!({"link": link, "level": level.wire()}))).await
    }

    /// Nível que o par `alias` tem na sessão `name` (o "Liberar" e o pôr no grupo com acesso completo).
    pub async fn pair_access(&self, name: &str, alias: &str, level: PairLevel) -> Result<(), Failure> {
        self.act(name, &["pair-access"], Some(json!({"alias": alias, "level": level.wire()})), false, 30).await.map(|_| ())
    }

    /// "Tentar agora" do par fora do ar: o servidor confere já as máquinas de fora; o estado novo chega pela lista.
    pub async fn check_external_pairs(&self) -> Result<(), Failure> {
        self.server_send(reqwest::Method::POST, &["external-pairs"], None, 60).await.map(|_| ())
    }

    /// O "Recusar" do pedido de acesso completo que a máquina `alias` fez na sessão.
    pub async fn pair_access_decline(&self, name: &str, alias: &str) -> Result<(), Failure> {
        self.act(name, &["pair-access-decline"], Some(json!({"alias": alias})), false, 30).await.map(|_| ())
    }

    /// Pede acesso completo à sessão de outra pessoa (`ask`) ou desiste do pedido, na máquina dela.
    pub async fn pair_access_request(&self, session: &str, ask: bool) -> Result<(), Failure> {
        let path = &["pair", "access-request"];
        if ask { self.server_send(reqwest::Method::POST, path, Some(json!({"session": session})), 30).await.map(|_| ()) }
        else { self.server_send_query(reqwest::Method::DELETE, path, &[("session", session)], None, 30).await.map(|_| ()) }
    }

    /// Desfaz o par com `alias::session` dos dois lados: "Sair do pareamento" e "Desfazer par".
    pub async fn leave_external_pair(&self, alias: &str, session: &str) -> Result<(), Failure> {
        self.server_send_query(reqwest::Method::DELETE, &["external-pairs", alias], &[("session", session)], None, 30).await.map(|_| ())
    }

    // Rota que sobe o Funnel: as recusas de `share_refusal` têm tela própria, e o resto segue como falha comum. O
    // servidor só responde com o link do Funnel aberto de fora: até 20 s do `tailscale status` mais 3 min de conferência,
    // então o prazo daqui fica acima disso para não desistir na véspera da resposta.
    async fn post_with_prerequisites<T: serde::de::DeserializeOwned>(&self, name: &str, action: &str, body: Option<Value>) -> Result<T, ShareFailure> {
        let mut req = self.client.post(self.endpoint(Some(name), Some(action))).timeout(Duration::from_secs(220));
        if let Some(body) = body { req = req.json(&body); }
        let r = req.send_by(self).await.map_err(|_| ShareFailure::Other(Failure::transport(true)))?;
        let status = r.status().as_u16();
        if matches!(status, 404 | 405 | 409) {
            let body = r.json::<Value>().await.unwrap_or(Value::Null);
            if let Some(refusal) = share_refusal(status, &body) { return Err(refusal); }
            return Err(ShareFailure::Other(Failure { status: Some(status), detail: failure_detail(Some(body), status), retry_after: None, uncertain: false, code: None }));
        }
        self.checked(r, true).await.map_err(ShareFailure::Other)?.json().await.map_err(|_| ShareFailure::Other(Failure::transport(true)))
    }

    /// Só consulta o que falta; não liga o Funnel.
    pub async fn share_prereqs(&self) -> Result<SharePrereqs, Failure> {
        let value = self.server_read(&["share", "prereqs"], &[], 15).await?;
        serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))
    }

    pub async fn shares(&self, name: &str) -> Result<Vec<ShareEntry>, Failure> {
        let value = self.read(name, &["share"], &[], 15).await?;
        serde_json::from_value(value.get("shares").cloned().unwrap_or(Value::Null)).map_err(|_| Failure::local("invalid_response"))
    }

    /// `id` revoga um aparelho; `None` encerra todos os convites da sessão.
    pub async fn share_revoke(&self, name: &str, id: Option<&str>) -> Result<(), Failure> {
        let path: Vec<&str> = std::iter::once("share").chain(id).collect();
        self.act(name, &path, None, true, 20).await.map(|_| ())
    }

    /// Tarefa sugerida pelo fim da conversa das sessões (422 quando nenhuma tem conversa).
    pub async fn suggest_group_task(&self, sessions: &[String]) -> Result<String, Failure> {
        let value = self.server_send(reqwest::Method::POST, &["pair", "task-suggestion"], Some(json!({"sessions": sessions})), 120).await?;
        value.get("task").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| Failure::local("invalid_response"))
    }

    /// O mesmo prompt para várias sessões do servidor, pela esteira do `/input` de cada uma. Responde 200 com o resultado por
    /// sessão, na ordem pedida: `(nome, entrega, motivo da falha)`.
    pub async fn broadcast(&self, names: &[String], text: &str) -> Result<Vec<(String, Delivery, Option<String>)>, Failure> {
        let value = self.server_send(reqwest::Method::POST, &["broadcast"], Some(json!({"names": names, "text": text})), 120).await?;
        let results = value.get("results").and_then(Value::as_object).ok_or_else(|| Failure::transport(true))?;
        Ok(names.iter().map(|name| {
            let result = results.get(name);
            let flag = |key: &str| result.and_then(|r| r.get(key)).and_then(Value::as_bool) == Some(true);
            let error = result.and_then(|r| r.get("error")).filter(|e| !e.is_null()).map(|e| match e {
                Value::String(text) => text.clone(),
                _ => e.get("msg").or_else(|| e.get("code")).and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| e.to_string()),
            });
            (name.clone(), Delivery { ok: flag("ok"), delivered: flag("delivered"), ..Default::default() }, error)
        }).collect())
    }

    // Leitura sem efeito colateral: queda é rede, nunca incerteza.
    pub async fn read(&self, name: &str, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Value, Failure> {
        let mut url = self.endpoint(Some(name), None);
        url.path_segments_mut().expect("validated HTTP base").extend(path);
        if !query.is_empty() { url.query_pairs_mut().extend_pairs(query); }
        let r = self.client.get(url).timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    pub async fn config(&self) -> Result<Value, Failure> {
        let mut url = self.route();
        url.path_segments_mut().expect("validated HTTP base").pop_if_empty().extend(["api", "config"]);
        let r = self.client.get(url).timeout(Duration::from_secs(15)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    /// Como `server_url`. O que o Connect recusa pergunta antes ao endereço salvo ainda não tentado; o que ele atende
    /// como aparelho sai já e deixa a pergunta correndo.
    pub(crate) async fn server_target(&self, method: &Method, path: &[&str], query: &[(&str, &str)]) -> Url {
        if connect_refuses(method, path) { route::reach_owner(self).await; } else if owner_path(path) { route::reach_owner_later(self); }
        self.server_url(path, query)
    }

    /// `/api/<path>` do servidor (fora de uma sessão), com o método pedido.
    fn server_url(&self, path: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = if owner_path(path) { route::owner_route(self) } else { self.route() };
        url.path_segments_mut().expect("validated HTTP base").pop_if_empty().push("api").extend(path);
        if !query.is_empty() { url.query_pairs_mut().extend_pairs(query); }
        url
    }

    /// Leitura do servidor (cotação, diário, estado da atualização): queda é rede, nunca incerteza.
    pub async fn server_read(&self, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Value, Failure> {
        let r = self.client.get(self.server_target(&Method::GET, path, query).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|e| Failure::lost("GET", &e, false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    /// SSE avulso do servidor (o andamento do sonho), já conferido; quem chama lê os eventos.
    pub async fn server_events(&self, path: &[&str]) -> Result<Response, Failure> { self.server_events_query(path, &[]).await }

    /// Como `server_events`, com parâmetros na URL.
    pub async fn server_events_query(&self, path: &[&str], query: &[(&str, &str)]) -> Result<Response, Failure> {
        let req = self.client.get(self.server_target(&Method::GET, path, query).await).header(header::ACCEPT, "text/event-stream");
        let r = tokio::time::timeout(Duration::from_secs(15), req.send_by(self)).await
            .map_err(|_| Failure::transport(false))?.map_err(|_| Failure::transport(false))?;
        // Sucesso volta sem ler o corpo; o prazo só pega o corpo de erro que nunca termina, e o fluxo segue sem prazo.
        let r = tokio::time::timeout(Duration::from_secs(15), self.checked(r, false)).await.map_err(|_| Failure::transport(false))??;
        if !r.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).unwrap_or("").starts_with("text/event-stream") {
            return Err(Failure::local("invalid_response"));
        }
        Ok(r)
    }

    /// Como `server_read`, com o valor de um cabeçalho da resposta (o total de conversas da busca).
    pub async fn server_read_header(&self, path: &[&str], query: &[(&str, &str)], seconds: u64, header: &str)
        -> Result<(Value, Option<String>), Failure> {
        let r = self.client.get(self.server_target(&Method::GET, path, query).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|e| Failure::lost("GET", &e, false))?;
        let r = self.checked(r, false).await?;
        let value = r.headers().get(header).and_then(|h| h.to_str().ok()).map(str::to_owned);
        Ok((r.json().await.map_err(|_| Failure::local("invalid_response"))?, value))
    }

    /// Arquivo inteiro do servidor (o diário), com o mesmo teto dos anexos.
    pub async fn server_bytes(&self, path: &[&str], seconds: u64) -> Result<Vec<u8>, Failure> { self.server_bytes_query(path, &[], seconds).await }

    /// Como `server_bytes`, com parâmetros na URL.
    pub async fn server_bytes_query(&self, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Vec<u8>, Failure> {
        let r = self.client.get(self.server_target(&Method::GET, path, query).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|_| Failure::transport(false))?;
        Self::capped_bytes(self.checked(r, false).await?).await
    }

    /// Corpo inteiro com o teto dos anexos: o tamanho declarado recusa antes de ler, e o lido confere de novo.
    async fn capped_bytes(r: Response) -> Result<Vec<u8>, Failure> {
        if r.content_length().is_some_and(|n| n > MAX_BYTES) { return Err(Failure::local("attach_too_big")); }
        let bytes = r.bytes().await.map_err(|_| Failure::transport(false))?;
        if bytes.len() as u64 > MAX_BYTES { return Err(Failure::local("attach_too_big")); }
        Ok(bytes.to_vec())
    }

    /// Bytes de uma rota da sessão (as imagens da revisão do trabalho), com consulta e o mesmo teto.
    pub async fn session_bytes(&self, name: &str, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Vec<u8>, Failure> {
        let mut url = self.endpoint(Some(name), None);
        url.path_segments_mut().expect("validated HTTP base").extend(path);
        if !query.is_empty() { url.query_pairs_mut().extend_pairs(query); }
        let r = self.client.get(url).timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        Self::capped_bytes(self.checked(r, false).await?).await
    }

    /// Mutação no servidor, sem retry: queda depois de enviar é incerteza.
    pub async fn server_post(&self, path: &[&str], seconds: u64) -> Result<Value, Failure> {
        let r = self.client.post(self.server_target(&Method::POST, path, &[]).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::transport(true))
    }

    pub async fn server_post_query(&self, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Value, Failure> {
        let r = self.client.post(self.server_target(&Method::POST, path, query).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|_| Failure::transport(true))?;
        self.checked(r, true).await?.json().await.map_err(|_| Failure::transport(true))
    }

    /// Mutação (PUT, POST, DELETE), com ou sem corpo JSON, sem retry: queda depois de enviar é incerteza.
    pub async fn server_send(&self, method: reqwest::Method, path: &[&str], body: Option<Value>, seconds: u64) -> Result<Value, Failure> {
        self.server_send_query(method, path, &[], body, seconds).await
    }

    pub async fn server_send_query(&self, method: reqwest::Method, path: &[&str], query: &[(&str, &str)], body: Option<Value>,
        seconds: u64) -> Result<Value, Failure> {
        let target = self.server_target(&method, path, query).await;
        let message = method == Method::POST && match path {
            ["broadcast"] => true,
            ["assistant", "pendings", _, "answer"] => true,
            ["sessions"] => body.as_ref().and_then(|b| b["initial_prompt"].as_str()).is_some_and(|p| !p.trim().is_empty()),
            _ => false,
        };
        self.send_to(method, target, body, seconds, message.then_some("person")).await
    }

    /// `path` sai agora por um endereço em que ninguém da rede lê o corpo.
    pub(crate) fn sends_privately(&self, path: &[&str]) -> bool { route::private_url(&self.server_url(path, &[])) }

    /// POST que não sai em claro pela rede: a rota é a do próprio envio, que pode ter mudado desde a tela.
    pub(crate) async fn server_send_private(&self, path: &[&str], body: Value, seconds: u64) -> Result<Value, Failure> {
        let target = self.server_target(&Method::POST, path, &[]).await;
        if !route::private_url(&target) { return Err(Failure { code: Some("connect_link_insecure".into()), ..Failure::local("connect_link_insecure") }); }
        self.send_to(Method::POST, target, Some(body), seconds, None).await
    }

    /// `server_send` para uma URL já montada.
    async fn send_to(&self, method: reqwest::Method, target: Url, body: Option<Value>, seconds: u64, source: Option<&str>) -> Result<Value, Failure> {
        let label = method.clone();
        // A resposta é lida como JSON; o fim do OAuth responde a página do navegador a quem não pede JSON.
        let mut req = self.client.request(method, target).header(header::ACCEPT, "application/json");
        if let Some(source) = source { req = with_source(req, source); }
        if let Some(body) = body { req = req.json(&body); }
        let r = req.timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|e| Failure::lost(label.as_str(), &e, true))?;
        let r = self.checked_as(r, true, label.as_str()).await?;
        // 204 não tem corpo para ler.
        if r.status() == StatusCode::NO_CONTENT { return Ok(Value::Null); }
        let bytes = r.bytes().await.map_err(|_| Failure::transport(true))?;
        // Corpo que não é JSON é resposta dada, não queda: o código separa os dois.
        serde_json::from_slice(&bytes).map_err(|_| Failure { code: Some("invalid_response".into()), ..Failure::transport(true) })
    }

    /// "Voltar aqui" da mudança de máquina: a recusa 409 volta com o corpo, que diz em `params.force` se dá para voltar
    /// sem a confirmação da outra máquina.
    pub async fn machine_move_back(&self, id: &str, force: bool, seconds: u64) -> Result<Value, (Failure, Option<Value>)> {
        let r = self.client.post(self.server_url(&["machine-moves", id, "back"], &[])).json(&serde_json::json!({"force": force}))
            .timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|e| (Failure::lost("POST", &e, true), None))?;
        if r.status() == StatusCode::CONFLICT {
            let body = r.json::<Value>().await.ok();
            let code = envelope_code(body.as_ref());
            let failure = Failure { status: Some(409), detail: failure_detail(body.clone(), 409).chars().take(500).collect(), retry_after: None,
                uncertain: false, code };
            return Err((failure, body));
        }
        let r = self.checked_as(r, true, "POST").await.map_err(|failure| (failure, None))?;
        if r.status() == StatusCode::NO_CONTENT { return Ok(Value::Null); }
        r.json().await.map_err(|_| (Failure::transport(true), None))
    }

    /// DELETE de conta: o 409 de conta em uso com a lista do que a prende volta como `Removed::Held`.
    pub async fn remove_account(&self, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Removed, Failure> {
        let r = self.client.delete(self.server_target(&Method::DELETE, path, query).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|_| Failure::transport(true))?;
        if r.status() == StatusCode::CONFLICT {
            let body = r.json::<Value>().await.ok();
            if let Some(holders) = body.as_ref().and_then(account_holders) { return Ok(Removed::Held(holders)); }
            let code = envelope_code(body.as_ref());
            return Err(Failure { status: Some(409), detail: failure_detail(body, 409).chars().take(500).collect(), retry_after: None, uncertain: false, code });
        }
        self.checked_as(r, true, "DELETE").await?.json().await.map(Removed::Done).map_err(|_| Failure::transport(true))
    }

    /// Rota do hub de sincronização: a sessão ali é o cookie `cp_sync`, não o token. Devolve também o `cp_sync=…` que a
    /// resposta trouxer, pra quem chama guardar em memória e mandar de volta.
    pub async fn hub(&self, method: reqwest::Method, path: &[&str], query: &[(&str, &str)], body: Option<Value>, cookie: Option<&str>,
        seconds: u64) -> Result<(Value, Option<String>), Failure> {
        let (post, label) = (method != reqwest::Method::GET, method.clone());
        let target = self.server_target(&method, path, query).await;
        let mut req = self.client.request(method, target);
        if let Some(cookie) = cookie {
            let mut value = header::HeaderValue::from_str(cookie).map_err(|_| Failure::local("invalid_token"))?;
            value.set_sensitive(true);
            req = req.header(header::COOKIE, value);
        }
        if let Some(body) = body { req = req.json(&body); }
        let r = req.timeout(Duration::from_secs(seconds)).send_by(self).await.map_err(|_| Failure::transport(post))?;
        // O 401 daqui é da sessão `cp_sync` ou da senha do login, com o mesmo código do porteiro do Connect: não recusa o aparelho.
        let r = checked_response(r, post, label.as_str(), None, Some(self)).await?;
        let session = r.headers().get_all(header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next()).find(|v| v.starts_with("cp_sync=")).map(str::to_owned);
        Ok((r.json().await.map_err(|_| Failure::local("invalid_response"))?, session))
    }

    /// Retoma uma conversa do arquivo. Já aberta numa sessão viva, o servidor responde 409 `erro_conversa_viva` com o nome
    /// dela em `params.sessao`: volta como `Resumed::Live`, para quem chamou abrir essa sessão em vez de mostrar erro.
    pub async fn resume_archive(&self, project: &str, session_id: &str, body: Value) -> Result<Resumed, Failure> {
        let r = self.client.post(self.server_url(&["archive", project, session_id, "resume"], &[])).json(&body)
            .timeout(Duration::from_secs(120)).send_by(self).await.map_err(|_| Failure::transport(true))?;
        if r.status() == StatusCode::CONFLICT {
            let body = r.json::<Value>().await.ok();
            let live = body.as_ref().and_then(|b| b.get("detail")).filter(|d| d.get("code").and_then(Value::as_str) == Some("erro_conversa_viva"))
                .and_then(|d| d.pointer("/params/sessao")).and_then(Value::as_str).filter(|name| !name.is_empty()).map(str::to_owned);
            if let Some(name) = live { return Ok(Resumed::Live(name)); }
            return Err(Failure { status: Some(409), detail: failure_detail(body, 409).chars().take(500).collect(), retry_after: None, uncertain: false, code: None });
        }
        let session = self.checked(r, true).await?.json().await.map_err(|_| Failure::local("invalid_response"))?;
        Ok(Resumed::New(session))
    }

    /// DELETE com parâmetros na URL (cancelar o login do Codex leva a tentativa na query).
    pub async fn server_delete(&self, path: &[&str], query: &[(&str, &str)], seconds: u64) -> Result<Value, Failure> {
        let r = self.client.delete(self.server_target(&Method::DELETE, path, query).await).timeout(Duration::from_secs(seconds)).send_by(self).await
            .map_err(|_| Failure::transport(true))?;
        self.checked_as(r, true, "DELETE").await?.json().await.map_err(|_| Failure::transport(true))
    }

    /// Manifesto da configuração compartilhada, com as etapas da leitura em `on` (`None` = Hangar sem etapas).
    pub async fn config_sync_manifest<F, Fut>(&self, on: F) -> Result<Value, Failure>
    where F: FnMut(Option<Value>) -> Fut, Fut: std::future::Future<Output = ()> {
        let req = self.client.get(self.server_url(&["config-sync", "manifest"], &[("stream", "1")]));
        self.ndjson(req, false, 60, on).await
    }

    /// Pacote da origem (gzip). `keys` é o JSON `{item: [chaves]}` das entradas marcadas.
    pub async fn config_sync_bundle(&self, items: &str, keys: Option<&str>) -> Result<Vec<u8>, Failure> {
        let mut query = vec![("items", items)];
        if let Some(keys) = keys { query.push(("keys", keys)); }
        let r = self.client.get(self.server_url(&["config-sync", "bundle"], &query)).timeout(Duration::from_secs(180)).send_by(self).await
            .map_err(|_| Failure::transport(false))?;
        Self::capped_bytes(self.checked(r, false).await?).await
    }

    /// Aplica o pacote no destino; o envio e a aplicação são o mesmo pedido, e as etapas chegam em `on`.
    pub async fn config_sync_apply<F, Fut>(&self, items: &str, bundle: Vec<u8>, on: F) -> Result<Value, Failure>
    where F: FnMut(Option<Value>) -> Fut, Fut: std::future::Future<Output = ()> {
        let req = self.client.post(self.server_url(&["config-sync", "apply"], &[("items", items), ("stream", "1")]))
            .header(header::CONTENT_TYPE, "application/gzip").body(bundle);
        self.ndjson(req, true, 600, on).await
    }

    /// Resposta NDJSON: `progress` vai para `on`, `done` é o resultado e `error` a falha. Hangar antigo ignora `stream=1`
    /// e responde JSON inteiro: `on(None)` e o corpo é o resultado. `seconds` vale para a resposta e para cada silêncio.
    async fn ndjson<F, Fut>(&self, req: reqwest::RequestBuilder, post: bool, seconds: u64, mut on: F) -> Result<Value, Failure>
    where F: FnMut(Option<Value>) -> Fut, Fut: std::future::Future<Output = ()> {
        use futures::StreamExt;
        let wait = Duration::from_secs(seconds);
        let cut = || if post { Failure { uncertain: true, ..Failure::local("shared_config_stream_cut") } } else { Failure::transport(false) };
        let r = tokio::time::timeout(wait, req.send_by(self)).await.map_err(|_| Failure::transport(post))?.map_err(|_| Failure::transport(post))?;
        let r = self.checked(r, post).await?;
        let ndjson = r.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).is_some_and(|t| t.starts_with("application/x-ndjson"));
        if !ndjson {
            on(None).await;
            return tokio::time::timeout(wait, r.json()).await.ok().and_then(Result::ok).ok_or_else(cut);
        }
        let mut chunks = std::pin::pin!(r.bytes_stream());
        let mut buf: Vec<u8> = Vec::new();
        loop {
            while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=end).collect();
                let Ok(event) = serde_json::from_slice::<Value>(&line) else { continue };
                match event.get("type").and_then(Value::as_str) {
                    Some("progress") => on(Some(event)).await,
                    Some("done") => return Ok(event.get("result").cloned().unwrap_or(Value::Null)),
                    Some("error") => {
                        let status = event.get("status").and_then(Value::as_u64).unwrap_or(500) as u16;
                        let detail = failure_detail(Some(json!({"detail": event.get("detail")})), status);
                        return Err(Failure { status: Some(status), detail: detail.chars().take(500).collect(), retry_after: None, uncertain: false, code: None });
                    }
                    _ => {}
                }
            }
            match tokio::time::timeout(wait, chunks.next()).await {
                Ok(Some(Ok(chunk))) => buf.extend_from_slice(&chunk),
                Ok(None) => {
                    // Última linha sem `\n` ainda é resposta; o stream não é lido de novo depois do fim.
                    if let Ok(event) = serde_json::from_slice::<Value>(&buf)
                        && event.get("type").and_then(Value::as_str) == Some("done") {
                        return Ok(event.get("result").cloned().unwrap_or(Value::Null));
                    }
                    return Err(Failure { uncertain: post, ..Failure::local("shared_config_stream_cut") });
                }
                _ => return Err(cut()),
            }
        }
    }

    /// Paleta do papel de parede desta máquina. O backend só responde a pedidos locais: ligado a outro
    /// servidor volta 403, e 404 quer dizer que o desktop não gera paleta.
    pub async fn desktop_palette(&self) -> Result<Value, Failure> {
        let mut url = self.route();
        url.path_segments_mut().expect("validated HTTP base").pop_if_empty().extend(["api", "desktop", "palette"]);
        let r = self.client.get(url).timeout(Duration::from_secs(10)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        self.checked(r, false).await?.json().await.map_err(|_| Failure::local("invalid_response"))
    }

    /// Foto do papel de parede desta máquina, para o fundo Desktop em Vidro. Mesma regra da paleta: 403 fora
    /// do loopback, 404 sem papel de parede.
    pub async fn desktop_wallpaper(&self) -> Result<Vec<u8>, Failure> {
        let mut url = self.route();
        url.path_segments_mut().expect("validated HTTP base").pop_if_empty().extend(["api", "desktop", "wallpaper"]);
        let r = self.client.get(url).timeout(Duration::from_secs(20)).send_by(self).await.map_err(|_| Failure::transport(false))?;
        let r = self.checked(r, false).await?;
        let limit = crate::media::BACKDROP_MAX_BYTES;
        if r.content_length().is_some_and(|n| n > limit) { return Err(Failure::local("backdrop_too_big")); }
        // Resposta sem tamanho declarado para no teto enquanto chega, sem juntar tudo antes de conferir.
        let mut body = Vec::new();
        let mut chunks = std::pin::pin!(r.bytes_stream());
        use futures::StreamExt;
        while let Some(chunk) = chunks.next().await {
            body.extend_from_slice(&chunk.map_err(|_| Failure::transport(false))?);
            if body.len() as u64 > limit { return Err(Failure::local("backdrop_too_big")); }
        }
        Ok(body)
    }

    /// O stream da conversa `name` ou, sem ela, o da lista. `music`: o player do PC está ligado.
    fn stream_url(&self, name: Option<&str>, cursor: &str, music: bool) -> Url {
        let mut url = self.endpoint(name, Some("events"));
        // O app junta a diferença da vista dos mods (`plugin_ui::apply_delta`), reconhece `caught_up`
        // (`settled=1`) e, sem cursor prévio, pede backfill curto (`backfill=16`) pois já lê `/history` em paralelo.
        if name.is_some() {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("ui_delta", "1");
            pairs.append_pair("settled", "1");
            if cursor.is_empty() {
                pairs.append_pair("backfill", "16");
            }
        } else if music && self.is_loopback() {
            // A música toca no computador do app: só a lista desta máquina liga o player no servidor.
            url.query_pairs_mut().append_pair("music", "1");
        }
        url
    }

    async fn stream(&self, name: Option<&str>, cursor: &str) -> Result<Response, Failure> {
        let url = self.stream_url(name, cursor, *music::wanted().borrow());
        let route = self.endpoint(name, Some("events"));
        let mut req = self.client.get(url).header(header::ACCEPT, "text/event-stream");
        if !cursor.is_empty() { req = req.header("Last-Event-ID", cursor); }
        let failed = |code: &str, answered: bool| diary::stream_open_failed(self, &route, name.is_none(), code, answered);
        let r = match tokio::time::timeout(Duration::from_secs(15), req.send_by(self)).await {
            Ok(Ok(r)) => r,
            Ok(Err(error)) => { failed(if error.is_timeout() { "timeout" } else { "rede" }, false); return Err(Failure::transport(false)); }
            Err(_) => { failed("timeout", false); return Err(Failure::transport(false)); }
        };
        let r = self.checked(r, false).await
            .inspect_err(|failure| if let Some(status) = failure.status { failed(&status.to_string(), true) })?;
        if !r.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).unwrap_or("").starts_with("text/event-stream") {
            return Err(Failure::local("invalid_response"));
        }
        Ok(r)
    }
}

pub struct History { pub events: Option<Vec<ChatEvent>>, pub etag: Option<String> }

/// Resultado de retomar do arquivo: a sessão nova, ou o nome da viva que já tem a conversa aberta.
pub enum Resumed { New(SessionInfo), Live(String) }

/// O que prende uma conta Claude que o servidor recusou apagar: sessões do Hangar e processos presos.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct AccountHolders {
    #[serde(default, rename = "sessoes")] pub sessions: Vec<String>,
    #[serde(default, rename = "processos")] pub processes: Vec<HeldProcess>,
}

/// `session` é a sessão de terminal que hospeda o processo, quando ele mora numa.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct HeldProcess {
    pub pid: u64,
    #[serde(default, rename = "nome")] pub name: Option<String>,
    #[serde(default, rename = "sessao")] pub session: Option<String>,
}

/// Apagar conta: feito, ou recusado com o que a prende, para a tela perguntar se libera (`release=1`).
pub enum Removed { Done(Value), Held(AccountHolders) }

/// A lista da recusa por conta em uso; servidor antigo não a manda, e lista vazia não tem o que liberar.
pub fn account_holders(body: &Value) -> Option<AccountHolders> {
    let detail = body.get("detail")?;
    if !matches!(detail.get("code")?.as_str()?, "erro_sessao_usa_conta" | "erro_processos_usam_conta") { return None; }
    let holders: AccountHolders = serde_json::from_value(detail.get("params")?.clone()).ok()?;
    (!holders.sessions.is_empty() || !holders.processes.is_empty()).then_some(holders)
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct ShareCreated { pub link: String, pub expires_at: f64 }

/// O convite de par tem a mesma forma do de compartilhamento: link e validade.
pub type PairInvite = ShareCreated;

/// Nível do par: `Full` escreve e tem o terminal; `View` lê e manda recado. Ausente (Hangar antigo) é `View`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairLevel { Full, #[default] View }

impl PairLevel {
    pub fn wire(self) -> &'static str { match self { PairLevel::Full => "full", PairLevel::View => "view" } }
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct PairAccepted { pub alias: String, pub owner: String, pub session: String, #[serde(default)] pub level: PairLevel }

#[derive(Clone, Debug, serde::Deserialize)]
pub struct ShareEntry { pub id: String, pub device: Option<String>, pub created_at: f64, pub redeemed_at: Option<f64>, pub expires_at: f64, pub pending: bool }

/// Tudo o que falta na máquina para o Funnel subir (operador, liberação na tailnet) e como resolver. `enable_url` só vem
/// com `funnel` faltando.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct SharePrereqs { pub missing: Vec<String>, pub fix: String, #[serde(deserialize_with = "tailscale_link")] pub enable_url: Option<String> }

/// O link vem do servidor e vai para `open_url`: só a página do Tailscale passa, qualquer outro esquema ou host vira `None`.
fn tailscale_link<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = <Option<String> as serde::Deserialize>::deserialize(d).unwrap_or(None);
    Ok(value.filter(|url| url.starts_with("https://login.tailscale.com/")))
}

/// `Unreachable`: o link do Funnel não abriu de fora no prazo (o servidor já revogou o convite); `NeedsRust`: a rota não
/// existe (backend sem o servidor Rust).
pub enum ShareFailure { Blocked(SharePrereqs), Unreachable { stage: String, detail: String }, NeedsRust, Other(Failure) }

/// Onde o endereço desta máquina parou de abrir; certificado que não saiu vence a etapa, porque é o motivo dela.
fn reach_stage(params: Option<&Value>) -> &'static str {
    let field = |k: &str| params.and_then(|p| p.get(k)).and_then(Value::as_str).unwrap_or_default();
    if field("cause").starts_with("connect_certificate_") { "certificate" } else if field("stage") == "dns" { "dns" } else { "funnel" }
}

pub fn reach_failure_text(stage: &str) -> String {
    crate::i18n::tr_shared(match stage {
        "certificate" => "share_reach_failed_certificate", "dns" => "share_reach_failed_dns", _ => "share_reach_failed_funnel",
    }, &[])
}

/// No aceite, a conferência vem antes do resgate: a pessoa pode tentar de novo com o mesmo convite.
pub fn invite_kept_text(refusal: &str) -> String { format!("{refusal} {}", crate::i18n::tr_shared("pair_accept_not_spent", &[])) }

/// Recusa da criação que a tela trata à parte; o resto segue como falha comum.
pub fn share_refusal(status: u16, body: &Value) -> Option<ShareFailure> {
    match status {
        // Só a rota ausente (sem código) ou a recusa explícita do Python; o 404 com código do Rust é falha comum.
        404 | 405 => match body.get("detail").and_then(|d| d.get("code")).and_then(Value::as_str) {
            None | Some("share_needs_rust_server") => Some(ShareFailure::NeedsRust),
            Some(_) => None,
        },
        409 => share_blocked(body).map(ShareFailure::Blocked).or_else(|| {
            let detail = body.get("detail")?;
            if detail.get("code")?.as_str()? != "share_reach_failed" { return None; }
            let field = |k: &str| detail.get("params").and_then(|p| p.get(k)).and_then(Value::as_str).unwrap_or_default().to_owned();
            Some(ShareFailure::Unreachable { stage: reach_stage(detail.get("params")).to_owned(), detail: field("detail") })
        }),
        _ => None,
    }
}

/// Lista vazia ainda é pré-requisito: o `fix` diz o que fazer.
pub fn share_blocked(body: &Value) -> Option<SharePrereqs> {
    let detail = body.get("detail")?;
    if detail.get("code")?.as_str()? != "erro_compartilhar_pre_requisito" { return None; }
    Some(detail.get("params").cloned().and_then(|p| serde_json::from_value(p).ok()).unwrap_or_default())
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Redeemed { pub token: String, pub session: String, pub owner: String, pub address: String }

/// Resgate do convite, sem seguir redirecionamento. O `token` é o que o app já tem para a máquina: com ele o convite novo
/// entra no mesmo token em vez de trocar de sessão.
pub async fn redeem_invite(address: &str, code: &str, device: &str, token: Option<&str>) -> Result<Redeemed, Failure> {
    let mut url = Url::parse(address).map_err(|_| Failure::local("invalid_url"))?;
    url.path_segments_mut().map_err(|_| Failure::local("invalid_url"))?.pop_if_empty().extend(["api", "guest", "redeem"]);
    let client = Client::builder().connect_timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none())
        .build().map_err(|_| Failure::local("network_error"))?;
    let mut body = json!({"code": code, "device": device});
    if let Some(token) = token { body["token"] = json!(token); }
    let r = client.post(url).json(&body).timeout(Duration::from_secs(20)).send().await
        .map_err(|_| Failure::transport(true))?;
    checked_response(r, true, "POST", None, None).await?.json().await.map_err(|_| Failure::local("invalid_response"))
}

/// `identity`: a entrada que fez o pedido; só ela perde o Connect num 401 (sem entrada, nada a recusar).
/// `reporter`: o servidor cujo diário recebe a falha (`None` fora dos pedidos do dono).
async fn checked_response(response: Response, post: bool, method: &str, identity: Option<&str>, reporter: Option<&Api>) -> Result<Response, Failure> {
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED { return Ok(response); }
    Err(failed_response(response, post, method, identity, reporter).await.1)
}

/// Respostas HTTP não-2xx que são o contrato normal de "ausente" ou "fora de escopo" (não são falhas
/// reais de comunicação e não devem poluir as falhas recentes nem a telemetria):
/// - `GET /api/fs/branches` 404: pasta escolhida não é um repositório Git;
/// - `GET /api/cotas/sugestao` 404: nenhuma conta Claude elegível para sugerir agora;
/// - `GET /api/orgs/invites` 409 `connect_not_linked`/`connect_unlinked`: máquina sem Connect ligado;
/// - `GET /api/transcription/models` 404 ou 405: servidor anterior à lista, que fica com o campo de texto;
/// - `GET /api/memory/graph` 404 ou 405: servidor anterior ao mapa da memória, que não aparece;
/// - `PUT /api/sessions/prewarm` 422 `erro_prewarm_nao_suportado`: máquina/pedido fora do escopo (ex.: Memória ligada).
fn is_expected_http(method: &str, path: &str, status: u16, code: Option<&str>) -> bool {
    let path = path.rfind("/api/").map_or(path, |at| &path[at..]);
    matches!(
        (method, path, status, code),
        ("GET", "/api/fs/branches", 404, _)
            | ("GET", "/api/cotas/sugestao", 404, _)
            | ("GET", "/api/transcription/models", 404 | 405, _)
            | ("GET", "/api/memory/graph", 404 | 405, _)
            | ("GET", "/api/orgs/invites", 409, Some("connect_not_linked" | "connect_unlinked"))
            | ("PUT", "/api/sessions/prewarm", 422, Some("erro_prewarm_nao_suportado"))
    )
}

/// A falha de uma resposta sem sucesso, com o corpo lido para quem precisa decidir por ele.
async fn failed_response(response: Response, post: bool, method: &str, identity: Option<&str>, reporter: Option<&Api>) -> (Option<Value>, Failure) {
    let status = response.status().as_u16();
    let url = response.url().clone();
    let sent = response.extensions().get::<SentMethod>().map(|sent| sent.0.clone());
    let method = sent.as_ref().map_or(method, Method::as_str);
    let retry_after = response.headers().get(header::RETRY_AFTER).and_then(|s| s.to_str().ok()).and_then(|s| s.parse().ok());
    // Antes do corpo: quem espera com prazo pode cancelar a leitura, e a recusa tem que valer mesmo assim.
    if status == 401 && let Some(identity) = identity { route::refused_at(identity, &url); }
    let body = response.json::<Value>().await.ok();
    let code = envelope_code(body.as_ref());
    if !is_expected_http(method, url.path(), status, code.as_deref()) {
        recent::record(method, &url, status, code.as_deref());
        if let Some(api) = reporter {
            // `server_starting` vem como texto em `detail`, sem envelope.
            let starting = body.as_ref().and_then(|b| b.get("detail")).and_then(Value::as_str) == Some("server_starting");
            diary::http_failure(api, method, &url, status, code.as_deref().or(starting.then_some("server_starting")));
        }
    }
    let detail = failure_detail(body.clone(), status);
    (body, Failure { status: Some(status), detail: detail.chars().take(500).collect(), retry_after, uncertain: post && status >= 500, code })
}

/// O `/input` não saiu daqui: a conexão não abriu (porta fechada, nome que não resolve) ou o pedido nem se montou.
/// Corte depois de conectar fica incerto: o servidor pode ter gravado.
fn input_not_sent(error: &reqwest::Error) -> bool { error.is_connect() || error.is_builder() }

/// Os 503 do `/input` que o servidor só dá antes de gravar. Lista fechada: a fila da sessão que ainda abre grava e
/// depois pode falhar com o código do ator (`other_terminal_life_changed`, `queue_io`), e isso fica incerto.
const INPUT_REFUSED_BEFORE_WRITE: &[&str] = &["runtime_unhealthy", "runtime_unavailable", "runtime_watcher",
    "orq_runs_unavailable", "codex_terminal_unadopted", "codex_sidecar_invalid", "claude_sidecar_invalid",
    "antigravity_sidecar_invalid", "opencode_sidecar_unreadable", "erro_lista_indisponivel", "erro_mux_indisponivel"];

/// A regra "não saiu" do `/input`, a mesma do `isInputRefusal` do core: só o 503 de código que vem antes de gravar
/// é recusa; o resto (`runtime_reply_lost` incluído) fica incerto. 408 é prazo de quem estava no meio: incerto.
fn settle_input_refusal(mut failure: Failure) -> Failure {
    match failure.status {
        Some(503) if failure.detail == "server_starting"
            || failure.code.as_deref().is_some_and(|code| INPUT_REFUSED_BEFORE_WRITE.contains(&code)) => failure.uncertain = false,
        Some(408) => failure.uncertain = true,
        _ => {}
    }
    failure
}

/// A recusa do `/input` anterior ao "Na conversa": campo desconhecido `delivery` (`extra_forbidden`).
fn rejects_delivery_field(body: Option<&Value>) -> bool {
    body.and_then(|b| b.get("detail")).and_then(Value::as_array).is_some_and(|items| items.iter().any(|item|
        item.get("type").and_then(Value::as_str) == Some("extra_forbidden")
            && item.get("loc").and_then(Value::as_array).and_then(|loc| loc.last()).and_then(Value::as_str) == Some("delivery")))
}

#[derive(Clone, serde::Deserialize, PartialEq)]
pub struct ExternalPairDto { pub local_session: String, pub alias: String, pub owner: String, pub session: String, pub address: String, pub token: String }

// O token é credencial: fica fora de qualquer log.
impl std::fmt::Debug for ExternalPairDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalPairDto").field("alias", &self.alias).field("session", &self.session).field("address", &self.address)
            .field("token", &"***").finish_non_exhaustive()
    }
}

impl Api {
    /// Pares externos das sessões deste servidor (só o dono lê).
    pub async fn external_pairs(&self) -> Result<Vec<ExternalPairDto>, Failure> {
        serde_json::from_value(self.server_read(&["external-pairs"], &[], 15).await?).map_err(|_| Failure::local("invalid_response"))
    }
}

/// Liga a sessão pareada ao token de convite que este app já tem para a máquina dela.
pub async fn attach_guest(address: &str, holder: &str, other: &str) -> Result<(), Failure> {
    Api::new(address, holder)?.server_send(reqwest::Method::POST, &["guest", "attach"], Some(json!({"token": other})), 15).await.map(|_| ())
}

#[cfg(test)]
mod tests;
