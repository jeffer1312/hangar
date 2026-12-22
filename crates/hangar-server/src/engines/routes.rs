use super::{
    body::{self, Schema},
    mirrors, probe, proxy, store,
};
use crate::{orchestration::truthy, routes::AppState, session_write::json_response};
use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::Response,
};
use serde_json::{Value, json};

fn visible(st: &crate::accounts::AccountService) -> Value {
    let mut entries = store::visible(&st.env);
    // A configuração do CLIProxy e as contas dele são as mesmas para todos os motores: uma leitura só.
    let local = proxy::local(&st.env);
    let mut accounts = None;
    for (_, item) in &mut entries {
        let result = local.as_ref().map(|local| proxy::serves(local.as_ref(), item["base_url"].as_str().unwrap_or("")));
        match result {
            Ok(true) => {
                item["cliproxy_accounts"] = json!([]);
                if let Some(binding) = item["cliproxy_binding"].as_str() {
                    match proxy::resolve_binding(st, binding) {
                        Ok(mut account) => {
                            account["binding"] = json!(binding);
                            item["cliproxy_bound_account"] = account;
                        }
                        Err(error) => item["cliproxy_binding_error"] = json!(error),
                    }
                }
                let listed = accounts.get_or_insert_with(|| proxy::list_accounts_with_problems(st));
                // Aviso, não erro: `cliproxy_error` tira o motor de uso, e as outras contas dele seguem boas.
                if let Ok((_, problems)) = &*listed && !problems.is_empty() { item["cliproxy_warning"] = json!(problems.join("; ")); }
                match listed {
                    Ok((accounts, _)) if !accounts.is_empty() => item["cliproxy_accounts"] = json!(accounts),
                    _ if item["cliproxy_bound_account"].is_object() =>
                        item["cliproxy_accounts"] = json!([item["cliproxy_bound_account"].clone()]),
                    Ok((_, problems)) if !problems.is_empty() => item["cliproxy_error"] = json!(problems.join("; ")),
                    Ok(_) => item["cliproxy_error"] = json!("nenhuma conta ChatGPT conectada no proxy"),
                    Err(e) => item["cliproxy_error"] = json!(e),
                }
            }
            Err(e) => item["cliproxy_error"] = json!(e),
            _ => {}
        }
    }
    json!(entries)
}

fn coded(status: u16, code: &str, msg: &str) -> Response {
    crate::provider_models::ModelError::coded(status, code, msg, json!({})).response()
}

pub fn matches(_method: &Method, path: &str) -> bool {
    path == "/api/providers"
        || path == "/api/engines"
        || path.starts_with("/api/engines/")
        || matches!(
            path,
            "/api/credenciais/sincronizar" | "/api/credenciais/apelido"
        )
        || path.starts_with("/api/credenciais/kimi/")
}

pub async fn serve(st: &AppState, req: Request) -> Response {
    let env = st.accounts.env.clone();
    let method = req.method().clone();
    let path = percent_encoding::percent_decode_str(req.uri().path())
        .decode_utf8_lossy()
        .into_owned();
    let headers = req.headers().clone();
    let bytes = if matches!(method, Method::POST | Method::PUT) {
        match crate::http_body_limit::read(req.into_body()).await {
            Ok(bytes) => bytes,
            Err(error) if crate::http_body_limit::is_limit(&error) => {
                return crate::http_body_limit::rejected();
            }
            Err(_) => return crate::http_cors::internal_error(),
        }
    } else {
        axum::body::Bytes::new()
    };
    if path == "/api/providers" && method == Method::GET {
        return match super::providers::read(&st.accounts).await {
            Ok(snapshot) => json_response(StatusCode::OK, snapshot.response()),
            Err(error) => crate::http_cors::json_guarded(
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                error.body(),
            ),
        };
    }
    if path == "/api/credenciais/apelido" && method == Method::PUT {
        let value = match body::typed(Schema::Alias, &bytes, &headers) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let (id, alias) = (
            value["id"].as_str().unwrap().to_owned(),
            value["apelido"].as_str().unwrap().to_owned(),
        );
        return match tokio::task::spawn_blocking(move || {
            crate::accounts::aliases::set(&env, &id, Some(&alias))
                .map(|aliases| json!({"id":id,"apelido":aliases.get(&id)}))
        })
        .await
        {
            Ok(Ok(value)) => json_response(StatusCode::OK, value),
            _ => crate::http_cors::internal_error(),
        };
    }
    if path == "/api/credenciais/sincronizar" && method == Method::POST {
        let body = match body::typed(Schema::Sync, &bytes, &headers) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let id = body["id"].as_str().unwrap();
        let Some(name) = id.strip_prefix("chave:") else {
            return coded(
                400,
                "erro_credencial_sem_chave",
                "só credencial de chave de API pode ser sincronizada",
            );
        };
        let catalog = store::state(&env).0;
        let Some(saved) = catalog.get(name).filter(|v| truthy(v)) else {
            return crate::provider_models::ModelError::coded(
                404,
                "erro_credencial_inexistente",
                &format!("credencial {name} não existe"),
                json!({"nome":name}),
            )
            .response();
        };
        let (base, key) = (
            saved["base_url"].as_str().unwrap_or(""),
            saved["api_key"].as_str().unwrap_or(""),
        );
        if base.is_empty() || key.is_empty() {
            return coded(
                409,
                "erro_credencial_incompleta",
                "credencial sem endereço ou sem chave",
            );
        }
        let models = probe::fetch(base, key).await.unwrap_or_default();
        let targets = sync_targets(&body);
        let (id, name, base, key) = (
            id.to_owned(),
            name.to_owned(),
            base.to_owned(),
            key.to_owned(),
        );
        let count = models.len();
        return match tokio::task::spawn_blocking(move || {
            mirrors::sync(&env, &name, &base, &key, &models, &targets)
        })
        .await
        {
            Ok(result) => json_response(
                StatusCode::OK,
                json!({"id":id,"modelos":count,"resultado":result}),
            ),
            Err(_) => coded(
                500,
                "erro_credencial_sincronizacao",
                "falha ao sincronizar credencial",
            ),
        };
    }
    if let Some(name) = path.strip_prefix("/api/credenciais/kimi/") {
        if method != Method::DELETE {
            return json_response(
                StatusCode::METHOD_NOT_ALLOWED,
                json!({"detail":"Method Not Allowed"}),
            );
        }
        let name = name.to_owned();
        return match tokio::task::spawn_blocking(move || {
            mirrors::remove(&env, &name, &["kimi".into()])
        })
        .await
        {
            Ok(result) if result["kimi"]["ok"] == true => {
                json_response(StatusCode::OK, json!({"ok":true}))
            }
            Ok(result) => coded(
                if ["nao-gerenciado", "nao-instalado"]
                    .contains(&result["kimi"]["motivo"].as_str().unwrap_or(""))
                {
                    404
                } else {
                    400
                },
                "erro_credencial_nao_gerenciada",
                "credencial nao gerenciada pelo app",
            ),
            Err(_) => coded(
                500,
                "erro_credencial_sincronizacao",
                "falha ao remover credencial",
            ),
        };
    }
    if path == "/api/engines/modelos" && method == Method::POST {
        let body = match body::typed(Schema::Probe, &bytes, &headers) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let (base, key) = if let Some(name) = body["nome"].as_str().filter(|s| !s.is_empty()) {
            if truthy(&body["base_url"]) || truthy(&body["api_key"]) {
                return coded(
                    400,
                    "erro_motor_nome_com_dados",
                    "nome já usa o motor salvo; não envie base_url/api_key junto",
                );
            }
            let catalog = store::state(&env).0;
            let Some(saved) = catalog.get(name).filter(|v| truthy(v)) else {
                return coded(404, "erro_motor_nao_encontrado", "motor nao encontrado");
            };
            (
                saved["base_url"].as_str().unwrap_or("").to_owned(),
                saved["api_key"].as_str().unwrap_or("").to_owned(),
            )
        } else {
            let (base, key) = (
                body["base_url"].as_str().unwrap_or(""),
                body["api_key"].as_str().unwrap_or(""),
            );
            if base.is_empty() || key.is_empty() {
                return coded(
                    400,
                    "erro_motor_nome_ou_dados",
                    "informe nome de um motor salvo, ou base_url + api_key",
                );
            }
            (base.into(), key.into())
        };
        let base = match store::base_url(&base) {
            Ok(b) => b,
            Err(e) => return crate::provider_models::ModelError::text(400, e).response(),
        };
        return match probe::fetch(&base, &key).await {
            Ok(models) => json_response(
                StatusCode::OK,
                json!({"modelos":models,"gateway":proxy::is_local(&env,&base).unwrap_or(false).then_some("cliproxyapi")}),
            ),
            Err(e) => e.response(),
        };
    }
    if path == "/api/engines/cliproxy/management-key" && method == Method::PUT {
        let body = match body::typed(Schema::Management, &bytes, &headers) {
            Ok(value) => value,
            Err(response) => return response,
        };
        if let Err(e) =
            proxy::set_management_key(&env, body["management_key"].as_str().unwrap_or(""))
        {
            return crate::provider_models::ModelError::text(400, e).response();
        }
        return json_response(StatusCode::OK, proxy::naming(&st.accounts).await);
    }
    if let Some(response) = super::cliproxy_setup::handle(st, &method, &path, &bytes).await {
        return response;
    }
    if path == "/api/engines/cliproxy" && method == Method::GET {
        let install = super::cliproxy_setup::status(st).await;
        let local = match proxy::local(&env) {
            Ok(Some(local)) => local,
            result => {
                return json_response(
                    StatusCode::OK,
                    json!({"found":false,"base_url":null,"models":[],"error":result.err(),"install":install}),
                );
            }
        };
        let models = match probe::fetch(&local.base_url, &local.api_key).await {
            Ok(models) => models,
            Err(e) => {
                return json_response(
                    StatusCode::OK,
                    json!({"found":true,"base_url":local.base_url,"models":[],"error":e.detail.as_str().unwrap_or("").replace(&local.api_key,"***"),"install":install}),
                );
            }
        };
        let mut result = proxy::naming(&st.accounts).await;
        result["install"] = install;
        result["connected"] = super::cliproxy_setup::connected(st);
        result["found"] = json!(true);
        result["base_url"] = json!(local.base_url);
        result["error"] = Value::Null;
        let mut models: Vec<_> = models
            .into_iter()
            .filter(|m| m["id"].as_str().is_some_and(|s| !s.starts_with("gpt-image-")))
            .collect();
        super::cliproxy_setup::fill_context(&env.codex_default, &mut models);
        result["models"] = json!(models);
        return json_response(StatusCode::OK, result);
    }
    let raw_body = if method == Method::PUT {
        match body::raw(&bytes) {
            Ok(value) => value,
            Err(response) => return response,
        }
    } else {
        Value::Null
    };
    let bound_models = if method == Method::PUT && let Some(name) = path.strip_prefix("/api/engines/")
        && (raw_body["cliproxy_binding"].is_string() || (raw_body.get("cliproxy_binding").is_none() && proxy::engine_binding(&env, name).is_some())) {
        let local = match proxy::local(&env) {
            Ok(Some(local)) => local,
            Ok(None) => return coded(400, "erro_cliproxy_ausente", "CLIProxyAPI local não configurado"),
            Err(error) => return coded(400, "erro_cliproxy_config", &error),
        };
        match probe::fetch(&local.base_url, &local.api_key).await {
            Ok(models) => Some(models),
            Err(_) => return coded(502, "erro_modelos_indisponiveis", "Não consegui conferir os modelos da conta ChatGPT no proxy."),
        }
    } else { None };
    let accounts = st.accounts.clone();
    let result = tokio::task::spawn_blocking(move || {
        if path == "/api/engines" && method == Method::GET {
            return (200, json!({"motores":visible(&accounts),"claude_provider_switch":true,"arquivo_corrompido":store::state(&env).1,"arquivo_caminho":store::path(&env)}));
        }
        let name = path.strip_prefix("/api/engines/").unwrap_or("");
        if method == Method::PUT && !name.is_empty() {
            let body = raw_body.as_object().cloned();
            let Some(mut body) = body else { return (400, json!({"detail":{"code":"erro_corpo_deve_ser_objeto","msg":"corpo deve ser um objeto","params":{}}})); };
            if body.remove("use_cliproxy_key") == Some(Value::Bool(true)) {
                let local = match proxy::local(&env) {
                    Ok(Some(local)) => local,
                    Ok(None) => return (400,json!({"detail":{"code":"erro_cliproxy_ausente","msg":"CLIProxyAPI local sem config ou sem api-keys","params":{}}})),
                    Err(e) => return (400,json!({"detail":e})),
                };
                if store::normalize_base(body.get("base_url").and_then(Value::as_str).unwrap_or("").trim()) != local.base_url {
                    return (400,json!({"detail":{"code":"erro_cliproxy_endereco","msg":"endereço diferente do CLIProxyAPI local","params":{}}}));
                }
                body.insert("api_key".into(),json!(local.api_key));
            }
            if body.remove("create_only") == Some(Value::Bool(true)) {
                return match store::create(&accounts, name, body, bound_models.as_deref()) {
                    Ok(true) => (200, json!({"motores":visible(&accounts)})),
                    Ok(false) => (409, json!({"detail":{"code":"erro_motor_ja_existe","msg":"já existe um motor com esse nome","params":{"name":name}}})),
                    Err(e) => (400, json!({"detail":e})),
                };
            }
            return match store::put(&accounts, name, body, bound_models.as_deref()) {
                Ok(()) => (200, json!({"motores":visible(&accounts)})),
                Err(e) => (400, json!({"detail":e})),
            };
        }
        if method == Method::DELETE && !name.is_empty() {
            return match store::remove(&env, name) {
                Ok(true) => {
                    let result=mirrors::remove(&env,name,&["pi".into(),"kimi".into(),"codex".into()]);
                    tracing::debug!(%result,"Espelhos do motor removido conferidos");
                    (200,json!({"ok":true}))
                },
                Ok(false) => (404, json!({"detail":{"code":"erro_motor_nao_encontrado","msg":"motor nao encontrado","params":{}}})),
                Err(e) => (400, json!({"detail":e})),
            };
        }
        (405, json!({"detail":"Method Not Allowed"}))
    }).await;
    match result {
        Ok((status, body)) => json_response(StatusCode::from_u16(status).unwrap(), body),
        Err(_) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"detail":"falha ao ler motores"}),
        ),
    }
}

const ROUTES: &[(&str, &str)] = &[
    ("/api/providers", "GET"),
    ("/api/engines", "GET"),
    ("/api/engines/{nome}", "PUT"),
    ("/api/engines/{nome}", "DELETE"),
    ("/api/engines/modelos", "POST"),
    ("/api/engines/cliproxy", "GET"),
    ("/api/engines/cliproxy/management-key", "PUT"),
    ("/api/engines/cliproxy/management-key/reset", "POST"),
    ("/api/engines/cliproxy/install", "GET"),
    ("/api/engines/cliproxy/install", "POST"),
    ("/api/engines/cliproxy/update", "POST"),
    ("/api/engines/cliproxy/adopt", "POST"),
    ("/api/engines/cliproxy/login", "POST"),
    ("/api/engines/cliproxy/login/{state}", "GET"),
    ("/api/engines/cliproxy/login/{state}/callback", "POST"),
    ("/api/credenciais/apelido", "PUT"),
    ("/api/credenciais/sincronizar", "POST"),
    ("/api/credenciais/kimi/{nome}", "DELETE"),
    ("/api/model-options", "GET"),
    ("/api/sessions/{name}/model/options", "GET"),
    ("/api/sessions/{name}/engine/model", "POST"),
    ("/api/sessions/{name}/engine/provider", "POST"),
];

async fn syntax_before_auth(request: Request, path: &str) -> Result<Request, Response> {
    let typed = match *request.method() {
        Method::POST => {
            path == "/api/engines/modelos"
                || path == "/api/credenciais/sincronizar"
                || (path.starts_with("/api/sessions/") && (path.ends_with("/engine/model") || path.ends_with("/engine/provider")))
        }
        Method::PUT => matches!(
            path,
            "/api/engines/cliproxy/management-key" | "/api/credenciais/apelido"
        ),
        _ => false,
    };
    if !typed || !crate::http_body_input::is_json(request.headers()) {
        return Ok(request);
    }
    let (parts, input) = request.into_parts();
    let bytes = crate::http_body_limit::read(input).await.map_err(|error| {
        if crate::http_body_limit::is_limit(&error) {
            crate::http_body_limit::rejected()
        } else {
            crate::http_cors::internal_error()
        }
    })?;
    if !bytes.is_empty() {
        let value = crate::orchestration::body::parse(&bytes)
            .map_err(|(status, error)| crate::http_cors::json_guarded(status, error))?;
        crate::orchestration::codec::discard(value);
    }
    Ok(Request::from_parts(parts, axum::body::Body::from(bytes)))
}

/// CORS e tamanho antecedem autenticação; resolução de método não executa dependências do handler.
pub async fn cors_layer(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<AppState>>,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let path = percent_encoding::percent_decode_str(request.uri().path())
        .decode_utf8_lossy()
        .into_owned();
    let owned = matches(request.method(), path.trim_end_matches('/'))
        || path.trim_end_matches('/') == "/api/model-options"
        || (path.starts_with("/api/sessions/")
            && (path.trim_end_matches('/').ends_with("/model/options")
                || path.trim_end_matches('/').ends_with("/engine/model")
                || path.trim_end_matches('/').ends_with("/engine/provider")));
    if !owned {
        return next.run(request).await;
    }
    let headers = request.headers().clone();
    let method = request.method().clone();
    if let Some(response) = crate::http_cors::preflight(&method, &headers) {
        return response;
    }
    let decision = crate::http_contract::resolve(ROUTES, method.as_str(), &path);
    let peer = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|peer| peer.0.ip())
        .unwrap_or(state.cfg.listen.ip());
    let https = state.cfg.trusted.resolve(peer, &headers).1;
    let mut response = if let Some(response) = crate::http_body_limit::precheck(&headers) {
        response
    } else if let Some(response) = crate::http_route_response::response(
        &decision,
        &method,
        request.uri(),
        &headers,
        https,
        &state.cfg.listen.to_string(),
    ) {
        response
    } else {
        match syntax_before_auth(request, &path).await {
            Ok(request) => next.run(request).await,
            Err(response) => response,
        }
    };
    crate::http_route_response::suppress_head(&method, &mut response);
    crate::http_cors::apply(&headers, &mut response);
    response
}


/// Os destinos pedidos em `alvos`; sem nenhum, os padrões. Destino recusado (o Kimi, por exemplo)
/// segue para o espelho, que o devolve como `alvo-desconhecido` sem gravar em outro lugar.
fn sync_targets(body: &Value) -> Vec<String> {
    let targets: Vec<String> = body["alvos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    if targets.is_empty() {
        mirrors::SYNC_TARGETS.map(str::to_owned).to_vec()
    } else {
        targets
    }
}

#[cfg(test)]
mod sync_targets_tests {
    use super::*;

    /// Destino pedido e recusado volta no resultado como recusado; nunca vira os outros destinos.
    #[test]
    fn an_explicit_refused_target_is_kept_not_replaced_by_the_defaults() {
        assert_eq!(sync_targets(&json!({"alvos": ["kimi"]})), ["kimi"]);
        assert_eq!(sync_targets(&json!({"alvos": ["codex", "kimi"]})), ["codex", "kimi"]);
    }

    #[test]
    fn no_target_asked_means_the_defaults() {
        assert_eq!(sync_targets(&json!({})), ["pi", "codex"]);
        assert_eq!(sync_targets(&json!({"alvos": []})), ["pi", "codex"]);
    }
}
