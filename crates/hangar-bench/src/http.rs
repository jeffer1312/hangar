//! Rotas do dono da bancada (`/api/bench`). A autenticação vem antes de ler corpo ou disco; o convidado recebe 403.
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_core::edge::Edge;
use hangar_core::http::{detail, json_response};
use serde_json::{Value, json};

use crate::draft::DraftUpdate;
use crate::newrun::EstimateRequest;
use crate::service::{Service, ServiceError, StartRequest};

const MAX_BODY: usize = 64 * 1024;

struct Http {
    edge: Edge,
    service: Arc<Service>,
}

/// O caminho é da bancada (a tabela das rotas do Rust).
#[must_use]
pub fn owns_path(path: &str) -> bool {
    path == "/api/bench" || path.starts_with("/api/bench/")
}

pub fn router<S: Clone + Send + Sync + 'static>(edge: Edge, service: Arc<Service>) -> Router<S> {
    Router::new()
        .route("/api/bench", axum::routing::any(public))
        .route("/api/bench/{*rest}", axum::routing::any(public))
        .with_state(Arc::new(Http { edge, service }))
}

async fn public(State(state): State<Arc<Http>>, peer: Result<ConnectInfo<SocketAddr>, axum::extract::rejection::ExtensionRejection>, request: Request) -> Response {
    if let Some(response) = hangar_core::http_cors::preflight(request.method(), request.headers()) {
        return response;
    }
    let headers = request.headers().clone();
    let mut response = reply(&state, peer.ok().map(|peer| peer.0), request).await;
    hangar_core::http_cors::apply(&headers, &mut response);
    response
}

fn error(failure: &ServiceError) -> Response {
    match failure {
        ServiceError::Unavailable => detail(StatusCode::SERVICE_UNAVAILABLE, "bench_unavailable", "a bancada ainda não está pronta neste servidor", json!({})),
        ServiceError::Invalid(message) => detail(StatusCode::BAD_REQUEST, "bench_invalid_request", message, json!({})),
        ServiceError::Refused(message) => detail(StatusCode::CONFLICT, "bench_estimate_refused", message, json!({})),
        ServiceError::Active { run_id } => {
            detail(StatusCode::CONFLICT, "bench_run_active", "já há uma rodada em andamento neste servidor", json!({"run_id": run_id}))
        }
        ServiceError::NotFound => detail(StatusCode::NOT_FOUND, "bench_run_not_found", "rodada ou execução desconhecida", json!({})),
        ServiceError::NotActive => detail(StatusCode::CONFLICT, "bench_run_not_active", "a rodada não está em andamento", json!({})),
        ServiceError::Finished => detail(StatusCode::CONFLICT, "bench_run_finished", "a rodada já tem todas as execuções registradas", json!({})),
        ServiceError::Conflict(draft) => {
            detail(StatusCode::CONFLICT, "bench_draft_conflict", "o rascunho mudou noutro aparelho; releia antes de gravar", json!({"draft": draft}))
        }
        ServiceError::TooLarge => detail(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", "rascunho acima de 32 KiB", json!({})),
        ServiceError::Hidden => {
            detail(StatusCode::FORBIDDEN, "bench_holdout_hidden", "este caso é da prova final escondida: só a nota total aparece", json!({}))
        }
        ServiceError::Io(message) => detail(StatusCode::INTERNAL_SERVER_ERROR, "bench_io_error", message, json!({})),
    }
}

/// Leitura do disco fora do laço do servidor.
async fn read(service: &Arc<Service>, job: impl FnOnce(&Service) -> Result<Value, ServiceError> + Send + 'static) -> Response {
    let service = service.clone();
    match tokio::task::spawn_blocking(move || job(&service)).await {
        Ok(Ok(value)) => json_response(StatusCode::OK, value),
        Ok(Err(failure)) => error(&failure),
        Err(join) => error(&ServiceError::Io(join.to_string())),
    }
}

/// O corpo JSON do pedido, ou a resposta de erro.
async fn body<T: serde::de::DeserializeOwned>(request: Request) -> Result<T, Response> {
    let Ok(bytes) = to_bytes(request.into_body(), MAX_BODY).await else {
        return Err(detail(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", "corpo acima de 64 KiB", json!({})));
    };
    serde_json::from_slice(&bytes)
        .map_err(|failure| detail(StatusCode::BAD_REQUEST, "bench_invalid_request", &format!("corpo inválido: {failure}"), json!({})))
}

/// Um parâmetro da query, decodificado.
fn query_param(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').filter_map(|pair| pair.split_once('=')).find(|(key, _)| *key == name).map(|(_, value)| {
        percent_encoding::percent_decode_str(&value.replace('+', " ")).decode_utf8_lossy().into_owned()
    })
    .filter(|value| !value.is_empty())
}

async fn reply(state: &Http, peer: Option<SocketAddr>, request: Request) -> Response {
    let socket = peer.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)));
    if let Err(response) = state.edge.owner_only(socket, &request, ("bench_owner_only", "só o dono vê e roda a bancada")).await {
        return response;
    }
    let segments: Vec<String> = request
        .uri()
        .path()
        .trim_start_matches('/')
        .split('/')
        .map(|part| percent_encoding::percent_decode_str(part).decode_utf8_lossy().into_owned())
        .collect();
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let method = request.method().clone();
    let service = &state.service;
    match (method, &segments[..]) {
        (Method::GET, ["api", "bench", "overview"]) => read(service, |service| Ok(service.overview())).await,
        (Method::GET, ["api", "bench", "runs", run_id]) => {
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.run(&run_id)).await
        }
        (Method::GET, ["api", "bench", "runs", run_id, "execs", exec_id]) => {
            let (run_id, exec_id) = ((*run_id).to_owned(), (*exec_id).to_owned());
            read(service, move |service| service.exec(&run_id, &exec_id)).await
        }
        (Method::GET, ["api", "bench", "competitors"]) => {
            let query = request.uri().query();
            let (suite, file) = (query_param(query, "suite"), query_param(query, "file"));
            read(service, move |service| Ok(service.competitors(suite.as_deref().map(std::path::Path::new), file.as_deref().map(std::path::Path::new)))).await
        }
        (Method::POST, ["api", "bench", "estimate"]) => {
            let body: EstimateRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match service.estimate(body).await {
                Ok(value) => json_response(StatusCode::OK, value),
                Err(failure) => error(&failure),
            }
        }
        (Method::GET, ["api", "bench", "draft"]) => read(service, Service::draft).await,
        (Method::PUT, ["api", "bench", "draft"]) => {
            let update: DraftUpdate = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            read(service, move |service| service.put_draft(update)).await
        }
        (Method::POST, ["api", "bench", "runs"]) => {
            let body: StartRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match service.start(body).await {
                Ok(run_id) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
                Err(failure) => error(&failure),
            }
        }
        (Method::POST, ["api", "bench", "runs", run_id, "stop"]) => match service.stop(run_id).await {
            Ok(()) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
            Err(failure) => error(&failure),
        },
        (Method::POST, ["api", "bench", "runs", run_id, "continue"]) => match service.resume(run_id).await {
            Ok(()) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
            Err(failure) => error(&failure),
        },
        (_, ["api", "bench", "overview" | "competitors" | "estimate" | "draft"] | ["api", "bench", "runs"] | ["api", "bench", "runs", _] | ["api", "bench", "runs", _, "execs", _])
        | (_, ["api", "bench", "runs", _, "stop" | "continue"]) => {
            detail(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "método não aceito nesta rota", json!({}))
        }
        _ => detail(StatusCode::NOT_FOUND, "not_found", "rota desconhecida", json!({})),
    }
}
