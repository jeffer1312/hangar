//! A aplicação pertence à tarefa do servidor, mesmo após desconexão do cliente.
use super::{
    apply::Apply,
    bundle::{Bundle, Error, Expected, Outcome},
    http,
};
use crate::{
    routes::{AppState, cors, owner_gate},
    session_write::json_response,
};
use axum::{
    body::{Body, to_bytes},
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, convert::Infallible, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

pub(crate) static APPLYING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Menos que o prazo de quem espera a resposta em outra máquina.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);
pub(crate) const BUSY: &str = "config_sync_busy";

#[cfg(test)]
#[path = "apply_http_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::TESTS;

fn busy() -> Error {
    Error::new(
        BUSY,
        "outra aplicação está em andamento nesta máquina",
        json!({}),
    )
}

fn interrupted() -> Error {
    Error::new("config_sync_failed", "falha ao aplicar a configuração", json!({}))
}

pub async fn handle(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let mut response = handle_inner(state, peer, request).await;
    cors(&headers, response.headers_mut());
    response
}

async fn handle_inner(state: Arc<AppState>, peer: SocketAddr, request: Request) -> Response {
    if request.method() != Method::POST {
        let mut response = json_response(
            StatusCode::METHOD_NOT_ALLOWED,
            json!({"detail":"Method Not Allowed"}),
        );
        response
            .headers_mut()
            .insert("allow", "POST".parse().unwrap());
        return response;
    }
    if let Err(response) = owner_gate(&state, peer, &request).await {
        return response;
    }
    let stream = match crate::auth::query_param(request.uri().query(), "stream") {
        None => false,
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => true,
            "0" | "false" | "f" | "no" | "n" | "off" => false,
            _ => {
                return json_response(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    json!({"detail":[{
                        "type":"bool_parsing", "loc":["query","stream"],
                        "msg":"Input should be a valid boolean, unable to interpret input", "input":value
                    }]}),
                );
            }
        },
    };
    let chosen = match http::items(
        &crate::auth::query_param(request.uri().query(), "items").unwrap_or_default(),
    ) {
        Ok(chosen) => chosen,
        Err(error) => return http::failure(StatusCode::BAD_REQUEST, error),
    };
    // A sincronização com a principal pode estar gravando: ninguém pediu essa aplicação, e ela acaba logo.
    let Ok(guard) = tokio::time::timeout(PATIENCE, APPLYING.lock()).await else {
        return http::failure(StatusCode::CONFLICT, busy());
    };
    if let Some(response) =
        crate::http_body_limit::precheck_with_limit(request.headers(), super::bundle::MAX_BUNDLE)
    {
        return response;
    }
    let raw = match to_bytes(request.into_body(), super::bundle::MAX_BUNDLE).await {
        Ok(raw) => raw,
        Err(error) if crate::http_body_limit::is_limit(&error) => {
            return crate::http_body_limit::rejected();
        }
        Err(_) => return http::failure(StatusCode::BAD_REQUEST, Error::invalid("pacote ilegível")),
    };
    let (bundle, guard) =
        match tokio::task::spawn_blocking(move || (Bundle::unpack(&raw), guard)).await {
            Ok((Ok(bundle), guard)) => (bundle, guard),
            Ok((Err(error), _guard)) => return http::failure(StatusCode::BAD_REQUEST, error),
            Err(_) => {
                return http::failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Error::invalid("falha ao ler o pacote"),
                );
            }
        };
    if !stream {
        let task = tokio::spawn(async move { work(state, bundle, chosen, None, guard).await });
        return match task.await.unwrap_or_else(|_| {
            Err((StatusCode::INTERNAL_SERVER_ERROR, interrupted()))
        }) {
            Ok(result) => json_response(StatusCode::OK, result),
            Err((status, error)) => http::failure(status, error),
        };
    }
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let _final_event = FinalEvent(sender.clone());
        let event = match work(state, bundle, chosen, Some(sender.clone()), guard).await {
            Ok(result) => json!({"type":"done","result":result}),
            Err((status, error)) => json!({"type":"error","status":status.as_u16(),
                "detail":crate::session_write::detail_body(error.code,&error.message,error.params)["detail"]}),
        };
        let _ = sender.send(event);
    });
    let lines =
        futures_util::stream::unfold((receiver, false), |(mut receiver, done)| async move {
            if done {
                return None;
            }
            let mut event = receiver.recv().await?;
            let final_event = event.get("type").is_some();
            if !final_event {
                let mut progress = serde_json::Map::new();
                progress.insert("type".into(), json!("progress"));
                progress.extend(
                    event
                        .as_object_mut()
                        .map(std::mem::take)
                        .unwrap_or_default(),
                );
                event = Value::Object(progress);
            }
            let line = format!(
                "{}\n",
                crate::transcript::pyjson::dumps_unicode(&event, false)
            );
            Some((Ok::<_, Infallible>(line), (receiver, final_event)))
        });
    (
        [
            ("content-type", "application/x-ndjson"),
            ("content-encoding", "identity"),
            ("cache-control", "no-store"),
        ],
        Body::from_stream(lines),
    )
        .into_response()
}

struct FinalEvent(tokio::sync::mpsc::UnboundedSender<Value>);
impl Drop for FinalEvent {
    fn drop(&mut self) {
        let _ = self
            .0
            .send(json!({"type":"error","status":499,"detail":"interrompido"}));
    }
}

/// Aplica só as entradas de `expected`, na mesma vez da cópia manual. Devolve o que cada uma deu e a pasta do backup.
/// `patience`: quanto esperar pela aplicação em andamento.
pub(crate) async fn apply_entries(
    state: Arc<AppState>,
    bundle: Bundle,
    expected: Expected,
    patience: Duration,
) -> Result<(BTreeMap<String, Outcome>, String), Error> {
    apply_entries_at(state, bundle, expected, patience, &stamp()).await
}

/// `stamp`: o nome da pasta do backup, para quem precisa sabê-lo antes da gravação.
pub(crate) async fn apply_entries_at(
    state: Arc<AppState>,
    bundle: Bundle,
    expected: Expected,
    patience: Duration,
    stamp: &str,
) -> Result<(BTreeMap<String, Outcome>, String), Error> {
    let stamp = stamp.to_owned();
    let Ok(guard) = tokio::time::timeout(patience, APPLYING.lock()).await else { return Err(busy()) };
    // Numa tarefa do servidor: quem pediu pode cair no meio da gravação.
    let task = tokio::spawn(async move {
        let _guard = guard;
        let owner = state.clone();
        let apply = tokio::task::spawn_blocking(move || prepare(&owner, bundle, None, &stamp)).await.map_err(|_| interrupted())?;
        let backups = apply.backups.to_string_lossy().into_owned();
        let items: BTreeSet<String> = expected.keys().filter_map(|entry| Some(entry.split_once('/')?.0.to_owned())).collect();
        let mut apply = super::apply_run::run_entries(apply, expected).await?;
        after(&state, &mut apply, &items.into_iter().collect::<Vec<_>>()).await;
        for warning in apply.report.values().filter_map(|result| result["warnings"].as_array()).flatten() {
            if warning["code"] == "config_sync_after_failed" {
                let cause = warning["params"]["step"].as_str().unwrap_or("");
                tracing::warn!(code = "main_machine_sync_failed", cause, "máquina principal: a entrada foi gravada, mas a integração dela falhou");
            }
        }
        // O mesmo que `POST /api/config` faz: o plugin do Claude só lê o ajuste do que foi publicado.
        if matches!(apply.outcomes.get("hangar_prefs/claude_function_hooks"), Some(Outcome::Applied { .. })) {
            tokio::spawn(super::state::publish_plugin(state));
        }
        Ok::<_, Error>((apply.outcomes, backups))
    });
    task.await.unwrap_or_else(|_| Err(interrupted()))
}

/// Devolve ao lugar uma entrada que é arquivo ou pasta, na mesma vez das aplicações. `from`: o que a gravação tinha posto no
/// backup; sem ele, a entrada sai. `still` confere, já na vez desta gravação, se o que está aqui é o que quem chama viu.
pub(crate) async fn put_back(
    state: Arc<AppState>,
    entry: String,
    at: PathBuf,
    from: Option<PathBuf>,
    patience: Duration,
    still: impl FnOnce(&Arc<AppState>) -> Result<(), Error> + Send + 'static,
) -> Result<(), Error> {
    let Ok(guard) = tokio::time::timeout(patience, APPLYING.lock()).await else { return Err(busy()) };
    let task = tokio::spawn(async move {
        let _guard = guard;
        let (owner, stamp) = (state.clone(), stamp());
        let item = entry.split('/').next().unwrap_or_default().to_owned();
        let moved = tokio::task::spawn_blocking(move || {
            still(&owner)?;
            let apply = prepare(&owner, Bundle::default(), None, &stamp);
            super::entries::put_back(&apply.context, &apply.backups, &entry, &at, from.as_deref()).map(|()| apply)
        });
        let mut apply = moved.await.map_err(|_| interrupted())??;
        after(&state, &mut apply, &[item]).await;
        Ok::<_, Error>(())
    });
    task.await.unwrap_or_else(|_| Err(interrupted()))
}

pub(crate) fn stamp() -> String {
    format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), crate::mods::state::random_hex(3))
}

fn prepare(
    state: &Arc<AppState>,
    bundle: Bundle,
    progress: Option<tokio::sync::mpsc::UnboundedSender<Value>>,
    stamp: &str,
) -> Apply {
    let mut context = http::full_context(state);
    context.progress = progress;
    let services = super::apply::Services {
        accounts: state.accounts.clone(),
        runtime_config: super::runtime::RuntimeConfig::from_state(state),
    };
    Apply::with_services(context, bundle, stamp, programs(&state.accounts.env), services)
}

async fn work(
    state: Arc<AppState>,
    bundle: Bundle,
    chosen: Vec<String>,
    progress: Option<tokio::sync::mpsc::UnboundedSender<Value>>,
    _guard: tokio::sync::MutexGuard<'static, ()>,
) -> Result<Value, (StatusCode, Error)> {
    let result = super::apply_run::run_items(prepare(&state, bundle, progress, &stamp()), &chosen).await;
    // A cópia manual muda o que se compara; na falha, parte pode ter sido gravada.
    state.main_machine.remeasure();
    state.main_machine.wake();
    let mut result = result.map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error))?;
    after(&state, &mut result, &chosen).await;
    Ok(result.report())
}

/// Os espelhos de skills, os hooks do Hangar e a integração do Codex acompanham o que foi gravado.
async fn after(state: &Arc<AppState>, result: &mut Apply, items: &[String]) {
    let codex_enabled = result
        .services.runtime_config
        .as_ref()
        .map(|config| crate::orchestration::truthy(&config.get("codex_sync")))
        .unwrap_or(true);
    let actions = super::state::NativeActions {
        state: state.clone(),
        repo: result.context.roots.hangar.clone().into(),
    };
    super::after::run(result, items, codex_enabled, &actions).await;
}

fn programs(
    env: &crate::accounts::environment::AccountEnvironment,
) -> std::collections::BTreeMap<String, String> {
    ["claude", "codex"]
        .into_iter()
        .chain(super::paths::PROGRAMS)
        .filter_map(|name| {
            super::cli_probe::resolve_program(name, env)
                .map(|path| (name.into(), path.to_string_lossy().into_owned()))
        })
        .collect()
}
