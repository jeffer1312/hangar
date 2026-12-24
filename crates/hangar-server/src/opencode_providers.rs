//! Provedores do OpenCode: a lista, as formas de entrar e as credenciais são do serviço dele. O Hangar só repassa:
//! nenhuma chave é gravada aqui nem volta numa resposta. Só o dono, e nunca uma sessão.
use crate::{mcp::identity, routes::AppState};
use axum::{
    Router,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{Method, StatusCode},
    response::Response,
    routing::{delete, get, post},
};
use hangar_core::http::{detail_body, json_response};
use hangar_opencode::{
    client::{CallError, Client, directory_query},
    service::Failure,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};

/// Recusa já é resposta: o `?` a devolve como está.
type Reply = Result<Response, Response>;

const PREFIX: &str = "/api/opencode/";
const BODY_LIMIT: usize = 32 * 1024;
/// Os que vêm antes dos outros, na ordem da tela do próprio OpenCode: a API não diz quais são.
const POPULAR: [&str; 8] = ["opencode", "opencode-go", "google-ai-plan", "openai", "anthropic", "claude-agent", "github-copilot", "google"];
/// Menor que isto não é segredo, e trocá-lo por "…" estragaria a frase.
const SECRET_MIN: usize = 4;

pub(crate) fn matches(method: &Method, path: &str) -> bool {
    let Some(rest) = path.strip_prefix(PREFIX) else { return false };
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.iter().any(|part| part.is_empty()) { return false; }
    match parts.as_slice() {
        ["providers"] => *method == Method::GET,
        ["providers", _, "key" | "login"] => *method == Method::POST,
        ["providers", _, "login", _, _] => matches!(*method, Method::GET | Method::DELETE),
        ["providers", _, "login", _, _, "code"] => *method == Method::POST,
        ["credentials", _] => *method == Method::DELETE,
        _ => false,
    }
}

pub(crate) fn router(st: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/opencode/providers", get(list))
        .route("/api/opencode/providers/{id}/key", post(connect_key))
        .route("/api/opencode/providers/{id}/login", post(start_login))
        .route("/api/opencode/providers/{id}/login/{kind}/{attempt}", get(login_status).delete(cancel_login))
        .route("/api/opencode/providers/{id}/login/{kind}/{attempt}/code", post(finish_login))
        .route("/api/opencode/credentials/{id}", delete(remove))
        .route_layer(axum::middleware::from_fn(owner_app))
        .with_state(st)
}

/// Uma sessão não mexe nas contas de quem a abriu.
async fn owner_app(req: Request, next: axum::middleware::Next) -> Response {
    if identity::presented(req.headers()) { return refuse(StatusCode::FORBIDDEN, "owner_only", "apenas o dono mexe nos provedores do OpenCode"); }
    next.run(req).await
}

fn refuse(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, detail_body(code, message, json!({})))
}

fn invalid() -> Response { refuse(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo inválido") }

fn unavailable(failure: Failure) -> Response {
    tracing::warn!(code = failure.code, cause = failure.cause, "provedores do OpenCode: o serviço não atendeu");
    refuse(StatusCode::BAD_GATEWAY, failure.code, &failure.detail)
}

/// O motivo é texto do OpenCode e vai à tela; o que a pessoa digitou não volta nele nem vai ao registro.
fn failed(mut error: CallError, typed: &[&str]) -> Response {
    tracing::warn!(cause = error.cause(), "provedores do OpenCode: pedido recusado");
    let mut secrets: Vec<&str> = typed.iter().copied().filter(|text| text.len() >= SECRET_MIN).collect();
    // Do maior para o menor: um campo que é pedaço da chave a quebraria, e o resto dela apareceria.
    secrets.sort_by_key(|text| std::cmp::Reverse(text.len()));
    // No texto inteiro: o `Display` corta a mensagem, e o começo de uma chave no limite passaria.
    if let CallError::Refused { message, .. } = &mut error { for text in secrets { *message = message.replace(text, "…"); } }
    match error.status() {
        Some(400..=499) => refuse(StatusCode::UNPROCESSABLE_ENTITY, "opencode_provider_refused", &error.to_string()),
        _ => refuse(StatusCode::BAD_GATEWAY, "opencode_service_failed", &error.to_string()),
    }
}

async fn body<T: DeserializeOwned>(req: Request) -> Result<T, Response> {
    let bytes = to_bytes(req.into_body(), BODY_LIMIT).await.map_err(|_| invalid())?;
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

fn saved_path(st: &AppState) -> PathBuf { st.hangar_dir.join("opencode-providers.json") }

fn segment(text: &str) -> String { percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string() }

fn scoped(st: &AppState, path: &str) -> String { format!("{path}?{}", directory_query(&crate::provider_models::opencode_folder(st))) }

fn integration(st: &AppState, id: &str, tail: &str) -> String { scoped(st, &format!("/api/integration/{}{tail}", segment(id))) }

/// `start`: sobe o serviço parado. Sem isso, `None` é o serviço fora do ar.
async fn client(st: &AppState, start: bool) -> Result<Option<Client>, Response> {
    let Some(runtime) = st.state.runtime.get() else {
        return Err(refuse(StatusCode::SERVICE_UNAVAILABLE, "runtime_unhealthy", "o runtime do servidor ainda não subiu"));
    };
    runtime.opencode_hub().client(start).await.map_err(unavailable)
}

async fn started(st: &AppState) -> Result<Client, Response> {
    client(st, true).await?.ok_or_else(|| refuse(StatusCode::BAD_GATEWAY, "opencode_service_failed", "o serviço do OpenCode não respondeu"))
}

/// Campos extras de uma forma de entrar. `None`: ela exige um campo que os apps não têm como responder.
fn fields(form: &Value) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for field in form.as_array().into_iter().flatten() {
        // O OpenCode só aceita o envio com todo link aberto.
        if field["type"] == "external" && !field["url"].as_str().is_some_and(web_url) { return None; }
        let drawn = matches!(field["type"].as_str(), Some("string" | "number" | "integer" | "boolean" | "external"));
        // O escondido vai aos apps sem desenho, só para mandarem o padrão dele.
        if !drawn || (field["hidden"] == true && field["default"].is_null()) {
            if field["required"] == true { return None; }
            continue;
        }
        let mut shown = Map::new();
        for name in ["key", "type", "title", "description", "required", "when", "placeholder", "default", "options", "custom", "url", "hidden"] {
            if !field[name].is_null() { shown.insert(name.into(), field[name].clone()); }
        }
        out.push(Value::Object(shown));
    }
    Some(out)
}

fn public(found: &Value) -> Option<Value> {
    let id = found["id"].as_str()?;
    let own_key = found["connections"].as_array().into_iter().flatten().any(|one| one["type"] == "credential");
    // Servidor MCP também é integração lá. O Go se liga pelo OpenCode: só aparece para quem já tem chave própria dele.
    if found["metadata"]["source"] == "mcp" || (id == "opencode-go" && !own_key) { return None; }
    let mut methods: Vec<Value> = found["methods"].as_array().into_iter().flatten()
        .filter(|method| matches!(method["type"].as_str(), Some("key" | "oauth" | "external" | "command")))
        .filter_map(|method| Some(json!({"type": method["type"], "id": method["id"], "label": method["label"], "fields": fields(&method["form"])?})))
        .collect();
    methods.sort_by_key(|method| method["type"] == "key");
    let connections: Vec<Value> = found["connections"].as_array().into_iter().flatten().map(|one| {
        let env = one["type"] == "env";
        json!({
            "id": if env { Value::Null } else { one["id"].clone() },
            "type": if env { json!("env") } else { one["method"].clone() },
            "label": if env { one["name"].clone() } else { one["label"].clone() },
            "problem": one["status"]["message"],
            // Com endereço, a credencial continua valendo e só falta autorizar nele.
            "problem_url": one["status"]["url"].as_str().filter(|url| web_url(url)),
            "shared": one["experimental"]["identity"],
        })
    }).collect();
    if methods.is_empty() && connections.is_empty() { return None; }
    Some(json!({"id": id, "name": found["name"].as_str().unwrap_or(id), "popular": POPULAR.contains(&id), "methods": methods, "connections": connections}))
}

/// Populares na ordem deles, o resto por nome.
fn providers(answer: &Value) -> Vec<Value> {
    let mut found: Vec<Value> = answer["data"].as_array().into_iter().flatten().filter_map(public).collect();
    found.sort_by_cached_key(|one| (POPULAR.iter().position(|id| one["id"] == *id).unwrap_or(POPULAR.len()), one["name"].as_str().unwrap_or_default().to_lowercase()));
    found
}

fn connected(found: &[Value]) -> Vec<Value> {
    found.iter().filter(|one| one["connections"].as_array().is_some_and(|list| !list.is_empty())).cloned().collect()
}

/// Os conectados da última leitura: a tela de Contas os mostra sem subir o serviço, que ocupa memória à toa.
fn saved(path: &std::path::Path) -> Vec<Value> {
    let raw = match hangar_core::fs::read_replaced(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => { tracing::warn!(kind = ?error.kind(), "provedores do OpenCode guardados não foram lidos"); return Vec::new(); }
    };
    serde_json::from_slice(&raw).unwrap_or_else(|error| { tracing::warn!(%error, "provedores do OpenCode guardados ilegíveis"); Vec::new() })
}

fn save(path: &std::path::Path, linked: Vec<Value>) {
    if saved(path) == linked { return; }
    if let Err(error) = hangar_core::fs::atomic_write(path, Value::from(linked).to_string().as_bytes()) {
        tracing::warn!(kind = ?error.kind(), "provedores do OpenCode não foram guardados");
    }
}

/// `start=0` é a tela de Contas: só os conectados, e sem subir o serviço.
#[derive(Deserialize)]
struct ListQuery { start: Option<String> }

async fn list(State(st): State<Arc<AppState>>, Query(asked): Query<ListQuery>) -> Reply {
    let answer = |installed: bool, found: Vec<Value>| Ok(json_response(StatusCode::OK, json!({"installed": installed, "providers": found})));
    if crate::cli_probe::resolve_program("opencode", &st.accounts.env).is_none() { return answer(false, Vec::new()); }
    let (start, path) = (asked.start.as_deref() != Some("0"), saved_path(&st));
    let listed = |found: &Value| found["data"].as_array().is_some_and(|list| !list.is_empty());
    let found = match client(&st, start).await? {
        Some(client) => Some(crate::provider_models::opencode_settled(&client, &scoped(&st, "/api/integration"), |found| !start || listed(found)).await
            .map_err(|error| failed(error, &[]))?).filter(listed),
        None => None,
    };
    // Parado ou ainda carregando: vale o guardado, que uma lista vazia não pode apagar.
    let Some(found) = found.as_ref().map(providers) else {
        if start { return Err(refuse(StatusCode::BAD_GATEWAY, "opencode_service_failed", "o OpenCode ainda está carregando os provedores; tente de novo")); }
        return answer(true, tokio::task::spawn_blocking(move || saved(&path)).await.unwrap_or_default());
    };
    let linked = connected(&found);
    let shown = if start { found } else { linked.clone() };
    let _ = tokio::task::spawn_blocking(move || save(&path, linked)).await;
    answer(true, shown)
}

#[derive(Deserialize)]
struct KeyBody {
    key: String,
    #[serde(default)]
    answer: Map<String, Value>,
    /// Credencial que esta chave substitui.
    replace: Option<String>,
}

fn with_answer(mut sent: Value, answer: &Map<String, Value>) -> Value {
    if !answer.is_empty() { sent["answer"] = Value::Object(answer.clone()); }
    sent
}

/// O que a pessoa digitou: um campo extra também pode ser segredo.
fn typed<'a>(answer: &'a Map<String, Value>, key: &'a str) -> Vec<&'a str> { answer.values().filter_map(Value::as_str).chain([key]).collect() }

async fn connect_key(State(st): State<Arc<AppState>>, Path(id): Path<String>, req: Request) -> Reply {
    let asked: KeyBody = body(req).await?;
    let key = asked.key.trim();
    if key.is_empty() { return Err(invalid()); }
    let client = started(&st).await?;
    let old = asked.replace.as_deref().filter(|old| !old.is_empty());
    // Já trocada em outro aparelho: gravar mais uma deixaria duas sem ninguém saber.
    if let Some(old) = old && !connection_exists(&st, &client, &id, old).await.map_err(|error| failed(error, &[]))? {
        return Err(refuse(StatusCode::CONFLICT, "opencode_account_gone", "Esta conta já foi trocada ou desconectada em outro lugar. Confira em Contas antes de pôr outra chave."));
    }
    client.call("POST", &integration(&st, &id, "/connect/key"), Some(&with_answer(json!({"key": key}), &asked.answer))).await
        .map_err(|error| failed(error, &typed(&asked.answer, key)))?;
    // A antiga só sai depois de a nova entrar.
    if let Some(old) = old && let Err(error) = drop_credential(&client, old).await {
        tracing::warn!(cause = error.cause(), "chave antiga do OpenCode não saiu");
        return Err(refuse(StatusCode::BAD_GATEWAY, "opencode_old_key_kept", "a chave nova entrou, mas a antiga continua no OpenCode"));
    }
    done()
}

/// O id vem do app: só sai a credencial que é mesmo deste provedor.
async fn connection_exists(st: &AppState, client: &Client, id: &str, old: &str) -> Result<bool, CallError> {
    let found = client.call("GET", &integration(st, id, ""), None).await?;
    Ok(found["data"]["connections"].as_array().into_iter().flatten().any(|one| one["id"] == old))
}

async fn drop_credential(client: &Client, id: &str) -> Result<Value, CallError> { client.call("DELETE", &format!("/api/credential/{}", segment(id)), None).await }

fn done() -> Reply { Ok(json_response(StatusCode::OK, json!({"ok": true}))) }

#[derive(Deserialize)]
struct LoginBody {
    method: String,
    #[serde(default)]
    answer: Map<String, Value>,
}

/// O endereço que o app abre no navegador da pessoa.
fn web_url(url: &str) -> bool { url.starts_with("https://") || url.starts_with("http://") }

async fn start_login(State(st): State<Arc<AppState>>, Path(id): Path<String>, req: Request) -> Reply {
    let asked: LoginBody = body(req).await?;
    let client = started(&st).await?;
    let found = client.call("GET", &integration(&st, &id, ""), None).await.map_err(|error| failed(error, &[]))?;
    let kind = found["data"]["methods"].as_array().into_iter().flatten().find(|method| method["id"] == asked.method.as_str())
        .and_then(|method| method["type"].as_str()).unwrap_or_default().to_owned();
    if !matches!(kind.as_str(), "oauth" | "external" | "command") {
        return Err(refuse(StatusCode::UNPROCESSABLE_ENTITY, "opencode_provider_refused", "o OpenCode não oferece mais essa forma de entrar"));
    }
    // O comando não aceita formulário.
    let none = Map::new();
    let sent = with_answer(json!({"methodID": asked.method}), if kind == "command" { &none } else { &asked.answer });
    let started = client.call("POST", &integration(&st, &id, &format!("/connect/{kind}")), Some(&sent)).await
        .map_err(|error| failed(error, &typed(&asked.answer, "")))?;
    if kind == "external" { return Ok(json_response(StatusCode::OK, json!({"done": true}))); }
    let attempt = &started["data"];
    let url = attempt["url"].as_str();
    if attempt["attemptID"].as_str().is_none() || url.is_some_and(|url| !web_url(url)) || (kind == "oauth" && url.is_none()) {
        tracing::warn!(kind = kind.as_str(), "login do OpenCode começou sem dizer como continuar");
        return Err(refuse(StatusCode::BAD_GATEWAY, "opencode_service_failed", "o OpenCode começou o login sem dizer como continuar"));
    }
    Ok(json_response(StatusCode::OK, json!({"done": false, "kind": kind, "attempt": attempt["attemptID"], "url": url, "instructions": attempt["instructions"],
        "code": attempt["mode"] == "code", "paste": attempt["paste"] == true, "notice": attempt["notice"]})))
}

fn attempt_path(st: &AppState, id: &str, kind: &str, attempt: &str, tail: &str) -> Option<String> {
    matches!(kind, "oauth" | "command").then(|| integration(st, id, &format!("/connect/{kind}/{}{tail}", segment(attempt))))
}

async fn login_status(State(st): State<Arc<AppState>>, Path((id, kind, attempt)): Path<(String, String, String)>) -> Reply {
    let path = attempt_path(&st, &id, &kind, &attempt, "").ok_or_else(invalid)?;
    let answer = |status: &Value, message: &Value| Ok(json_response(StatusCode::OK, json!({"status": status, "message": message})));
    let expired = || {
        tracing::warn!(kind = kind.as_str(), "tentativa de login do OpenCode não existe mais");
        answer(&json!("expired"), &Value::Null)
    };
    // Serviço parado ou reiniciado perdeu a tentativa: esperar ou subi-lo não a traz de volta.
    let Some(client) = client(&st, false).await? else { return expired() };
    let found = match client.call("GET", &path, None).await {
        Ok(found) => found,
        // O provedor some da lista por um instante quando o OpenCode relê os plugins; a tentativa segue aberta.
        Err(CallError::Refused { status: 404, tag, .. }) if tag == "IntegrationNotFoundError" => return answer(&json!("pending"), &Value::Null),
        Err(error) if error.status() == Some(404) => return expired(),
        Err(error) => return Err(failed(error, &[])),
    };
    let status = &found["data"]["status"];
    if status != "pending" && status != "complete" { tracing::warn!(kind = kind.as_str(), status = status.as_str().unwrap_or_default(), "login do OpenCode não terminou"); }
    answer(status, &found["data"]["message"])
}

#[derive(Deserialize)]
struct CodeBody { code: String }

async fn finish_login(State(st): State<Arc<AppState>>, Path((id, kind, attempt)): Path<(String, String, String)>, req: Request) -> Reply {
    let asked: CodeBody = body(req).await?;
    let code = asked.code.trim();
    let path = attempt_path(&st, &id, &kind, &attempt, "/complete").filter(|_| kind == "oauth" && !code.is_empty()).ok_or_else(invalid)?;
    started(&st).await?.call("POST", &path, Some(&json!({"code": code}))).await.map_err(|error| failed(error, &[code]))?;
    done()
}

async fn cancel_login(State(st): State<Arc<AppState>>, Path((id, kind, attempt)): Path<(String, String, String)>) -> Reply {
    let path = attempt_path(&st, &id, &kind, &attempt, "").ok_or_else(invalid)?;
    let Some(client) = client(&st, false).await? else { return done() };
    match client.call("DELETE", &path, None).await {
        Err(error) if error.status() != Some(404) => Err(failed(error, &[])),
        _ => done(),
    }
}

async fn remove(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Reply {
    drop_credential(&started(&st).await?, &id).await.map_err(|error| failed(error, &[]))?;
    done()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Value {
        json!({"data": [
            {"id": "zeta", "name": "Zeta", "methods": [{"type": "key"}], "connections": []},
            {"id": "abacus", "name": "abacus", "methods": [{"type": "key", "label": "Chave", "form": [
                {"key": "url", "type": "string", "title": "Endereço", "required": true, "format": "uri"},
                {"key": "secreto", "type": "string", "hidden": true},
                {"key": "origem", "type": "string", "hidden": true, "required": true, "default": "hangar"},
                {"key": "regioes", "type": "multiselect", "options": []}]}], "connections": []},
            {"id": "openai", "name": "OpenAI", "methods": [{"type": "oauth", "id": "chatgpt", "label": "Entrar com ChatGPT"}, {"type": "env", "names": ["OPENAI_API_KEY"]}],
                "connections": [{"type": "credential", "id": "crd_1", "label": "ChatGPT", "method": "oauth", "status": {"status": "needs_auth", "message": "entre de novo", "url": "https://auth.example/de-novo"}, "experimental": {"identity": "empresa"}}]},
            {"id": "kimi", "name": "Kimi", "methods": [{"type": "env", "names": ["KIMI_API_KEY"]}], "connections": [{"type": "env", "name": "KIMI_API_KEY"}]},
            {"id": "so-ambiente", "name": "Só ambiente", "methods": [{"type": "env", "names": ["X"]}], "connections": []},
            {"id": "arquivos", "name": "Arquivos", "metadata": {"source": "mcp"}, "methods": [{"type": "oauth", "id": "mcp"}], "connections": [{"type": "credential", "id": "crd_9", "label": "x", "method": "oauth"}]},
            {"id": "opencode-go", "name": "OpenCode Go", "methods": [{"type": "key"}], "connections": [{"type": "env", "name": "OPENCODE_API_KEY"}]},
            {"id": "dificil", "name": "Difícil", "methods": [{"type": "key", "form": [{"key": "a", "type": "multiselect", "required": true}]}], "connections": []},
            {"id": "sem-link", "name": "Sem link", "methods": [{"type": "key", "form": [{"key": "termos", "type": "external", "url": "javascript:alert(1)"}]}], "connections": []},
        ]})
    }

    fn ids(found: &[Value]) -> Vec<&str> { found.iter().filter_map(|one| one["id"].as_str()).collect() }

    #[test]
    fn popular_providers_come_first_and_what_is_not_a_provider_to_connect_is_left_out() {
        let found = providers(&answer());
        assert_eq!(ids(&found), ["openai", "abacus", "kimi", "zeta"]);
        assert_eq!(ids(&connected(&found)), ["openai", "kimi"]);
    }

    #[test]
    fn a_connection_says_how_it_was_made_and_the_environment_one_cannot_be_removed() {
        let found = providers(&answer());
        assert_eq!(found[0]["connections"], json!([{"id": "crd_1", "type": "oauth", "label": "ChatGPT", "problem": "entre de novo",
            "problem_url": "https://auth.example/de-novo", "shared": "empresa"}]));
        assert_eq!(found[2]["connections"], json!([{"id": null, "type": "env", "label": "KIMI_API_KEY", "problem": null, "problem_url": null, "shared": null}]));
    }

    #[test]
    fn a_form_shows_only_the_fields_the_apps_draw() {
        let found = providers(&answer());
        assert_eq!(found[1]["methods"][0]["fields"], json!([{"key": "url", "type": "string", "title": "Endereço", "required": true},
            {"key": "origem", "type": "string", "hidden": true, "required": true, "default": "hangar"}]));
    }

    #[tokio::test]
    async fn a_refusal_never_repeats_the_typed_key() {
        // A segunda cópia começa antes do limite do texto mostrado e termina depois dele.
        let message = format!("chave chave-de-teste inválida {} chave-de-teste", "x".repeat(460));
        let refused = CallError::Refused { status: 400, tag: "InvalidRequestError".into(), message };
        // O campo extra é um pedaço da chave.
        let response = failed(refused, &["chave", "chave-de-teste"]);
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let raw = to_bytes(response.into_body(), BODY_LIMIT).await.unwrap();
        let shown: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(shown["detail"]["code"], "opencode_provider_refused");
        let msg = shown["detail"]["msg"].as_str().unwrap();
        assert!(!msg.contains("de-teste") && !msg.contains("chave-"), "{msg}");
        let extra = Map::from_iter([("token".to_owned(), json!("segredo-extra")), ("porta".to_owned(), json!(8080))]);
        assert_eq!(typed(&extra, "chave-de-teste"), ["segredo-extra", "chave-de-teste"]);
    }

    #[test]
    fn only_a_web_address_is_sent_to_the_browser() {
        assert!(web_url("https://auth.example/login"));
        for bad in ["javascript:alert(1)", "file:///etc/passwd", ""] { assert!(!web_url(bad), "{bad}"); }
    }

    #[test]
    fn every_route_is_the_rust_ones() {
        for (method, path) in [(Method::GET, "providers"), (Method::POST, "providers/openai/key"), (Method::POST, "providers/openai/login"),
            (Method::GET, "providers/openai/login/oauth/atm_1"), (Method::DELETE, "providers/openai/login/oauth/atm_1"),
            (Method::POST, "providers/openai/login/oauth/atm_1/code"), (Method::DELETE, "credentials/crd_1")] {
            assert!(matches(&method, &format!("{PREFIX}{path}")), "{method} {path}");
        }
        for (method, path) in [(Method::POST, "providers"), (Method::GET, "credentials/crd_1"), (Method::POST, "providers//key"), (Method::GET, "")] {
            assert!(!matches(&method, &format!("{PREFIX}{path}")), "{method} {path}");
        }
    }
}
