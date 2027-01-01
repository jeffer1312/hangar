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

use crate::cases::ReviewRequest;
use crate::draft::DraftUpdate;
use crate::generate::write::CaseRequest;
use crate::newrun::EstimateRequest;
use crate::roster::{NewCompetitor, VariantRequest};
use crate::service::{Service, ServiceError, StartRequest};

const MAX_BODY: usize = 64 * 1024;

struct Http {
    edge: Edge,
    service: Arc<Service>,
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

pub(crate) fn error(failure: &ServiceError) -> Response {
    match failure {
        ServiceError::Unavailable => detail(StatusCode::SERVICE_UNAVAILABLE, "bench_unavailable", "a bancada ainda não está pronta neste servidor", json!({})),
        ServiceError::Invalid(message) => detail(StatusCode::BAD_REQUEST, "bench_invalid_request", message, json!({})),
        ServiceError::CloneMissing(message) => detail(StatusCode::CONFLICT, "bench_clone_missing", message, json!({})),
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
        ServiceError::CheckActive { check_id } => {
            detail(StatusCode::CONFLICT, "bench_case_check_active", "já há uma conferência de caso rodando neste servidor", json!({"check_id": check_id}))
        }
        ServiceError::CaseExists(message) => detail(StatusCode::CONFLICT, "bench_case_exists", message, json!({})),
        ServiceError::NotChecked(message) => detail(StatusCode::CONFLICT, "bench_case_not_checked", message, json!({})),
        ServiceError::Missing(message) => detail(StatusCode::NOT_FOUND, "bench_not_found", message, json!({})),
        ServiceError::LastTest => {
            detail(StatusCode::CONFLICT, "bench_case_last_test", "é o último teste que dá nota no caso; sem ele o caso não tem nota", json!({}))
        }
        ServiceError::RunUnfinished { run_id } => detail(
            StatusCode::CONFLICT,
            "bench_case_run_unfinished",
            "a última rodada desta suíte ainda não terminou (anda, para ou tem execução sem registro); termine-a pelo Continuar antes de tirar um teste, senão ela daria nota com o caso mudado",
            json!({"run_id": run_id}),
        ),
        ServiceError::CompetitorExists(message) => detail(StatusCode::CONFLICT, "bench_competitor_exists", message, json!({})),
        ServiceError::CompetitorRan => detail(
            StatusCode::CONFLICT,
            "bench_competitor_ran",
            "o competidor já entrou numa rodada; tirá-lo apagaria o nome do histórico",
            json!({}),
        ),
        ServiceError::NotPaused => {
            detail(StatusCode::CONFLICT, "bench_competitor_not_paused", "este agente não está pausado nesta comparação", json!({}))
        }
        ServiceError::RequestTaken { run_id } => detail(
            StatusCode::CONFLICT,
            "bench_request_conflict",
            "este pedido já começou outro tipo de rodada; releia o rascunho e comece de novo",
            json!({"run_id": run_id}),
        ),
        ServiceError::DuelBlind => {
            detail(StatusCode::CONFLICT, "bench_duel_blind", "os lados do duelo só se abrem depois dos votos", json!({}))
        }
        ServiceError::Duel { refusal, duel } => crate::duel::http::refused(*refusal, duel),
        ServiceError::NoImage => detail(StatusCode::NOT_FOUND, "bench_duel_no_image", "este servidor não tem navegador para gerar a imagem da página", json!({})),
        ServiceError::ImageFailed(message) => detail(StatusCode::SERVICE_UNAVAILABLE, "bench_duel_image_failed", message, json!({})),
        ServiceError::Io(message) => detail(StatusCode::INTERNAL_SERVER_ERROR, "bench_io_error", message, json!({})),
    }
}

/// Trabalho de disco fora do laço do servidor.
pub(crate) async fn on_disk<T: Send + 'static>(job: impl FnOnce() -> Result<T, ServiceError> + Send + 'static) -> Result<T, ServiceError> {
    tokio::task::spawn_blocking(job).await.unwrap_or_else(|join| Err(ServiceError::Io(join.to_string())))
}

/// O JSON que `job` lê, ou o erro dele.
pub(crate) async fn read(service: &Arc<Service>, job: impl FnOnce(&Service) -> Result<Value, ServiceError> + Send + 'static) -> Response {
    let service = service.clone();
    match on_disk(move || job(&service)).await {
        Ok(value) => json_response(StatusCode::OK, value),
        Err(failure) => error(&failure),
    }
}

/// O corpo JSON do pedido, ou a resposta de erro.
pub(crate) async fn body<T: serde::de::DeserializeOwned>(request: Request) -> Result<T, Response> {
    let Ok(bytes) = to_bytes(request.into_body(), MAX_BODY).await else {
        return Err(detail(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", "corpo acima de 64 KiB", json!({})));
    };
    serde_json::from_slice(&bytes)
        .map_err(|failure| detail(StatusCode::BAD_REQUEST, "bench_invalid_request", &format!("corpo inválido: {failure}"), json!({})))
}

/// Corpo do `POST runs/{id}/continue`: vazio continua com o mesmo teto.
#[derive(Debug, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinueRequest {
    #[serde(default)]
    max_usd: Option<f64>,
}

fn continue_body(bytes: &[u8]) -> Result<ContinueRequest, String> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(ContinueRequest::default());
    }
    serde_json::from_slice(bytes).map_err(|failure| format!("corpo inválido: {failure}"))
}

/// Um parâmetro da query, decodificado.
pub(crate) fn query_param(query: Option<&str>, name: &str) -> Option<String> {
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
    // A senha é a mesma do dono: quem se identifica como sessão é agente, e a rodada é só do dono.
    if method == Method::POST
        && matches!(&segments[..], ["api", "bench", "runs" | "duels" | "requests", ..])
        && hangar_core::agent_headers::presented(request.headers())
    {
        return detail(StatusCode::FORBIDDEN, hangar_session_open_policy::BENCH_OPEN_REFUSED, hangar_session_open_policy::BENCH_OWNER_ONLY, json!({}));
    }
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
            let file = query_param(request.uri().query(), "file");
            read(service, move |service| Ok(service.competitors(file.as_deref().map(std::path::Path::new)))).await
        }
        (Method::POST, ["api", "bench", "competitors"]) => {
            let body: NewCompetitor = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match tokio::task::spawn_blocking({
                let service = service.clone();
                move || service.add_competitor(&body)
            })
            .await
            {
                Ok(Ok(value)) => json_response(StatusCode::CREATED, value),
                Ok(Err(failure)) => error(&failure),
                Err(join) => error(&ServiceError::Io(join.to_string())),
            }
        }
        (Method::POST, ["api", "bench", "competitors", "variant"]) => {
            let body: VariantRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            read(service, move |service| service.variant(&body)).await
        }
        (Method::DELETE, ["api", "bench", "competitors", id]) => {
            let (id, file) = ((*id).to_owned(), query_param(request.uri().query(), "file"));
            read(service, move |service| service.remove_competitor(&id, file.as_deref().map(std::path::Path::new))).await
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
        (Method::GET, ["api", "bench", "suites", "cases"]) => {
            let Some(suite) = query_param(request.uri().query(), "suite") else { return error(&ServiceError::Invalid("falta ?suite=".to_owned())) };
            read(service, move |service| service.suite_cases(std::path::Path::new(&suite))).await
        }
        (Method::GET, ["api", "bench", "suites", "case"]) => {
            let query = request.uri().query();
            let (Some(suite), Some(case)) = (query_param(query, "suite"), query_param(query, "case")) else {
                return error(&ServiceError::Invalid("falta ?suite= e ?case=".to_owned()));
            };
            read(service, move |service| service.suite_case(std::path::Path::new(&suite), &case)).await
        }
        (Method::POST, ["api", "bench", "suites", "cases", action @ ("keep" | "drop-test")]) => {
            let keep = *action == "keep";
            let body: ReviewRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            let now = chrono::Utc::now();
            if keep {
                return read(service, move |service| service.keep_test(&body, now)).await;
            }
            match service.drop_test(&body, now).await {
                Ok(value) => json_response(StatusCode::OK, value),
                Err(failure) => error(&failure),
            }
        }
        (Method::POST, ["api", "bench", "cases", "check"]) => {
            let body: CaseRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match service.start_check(body).await {
                Ok(check_id) => json_response(StatusCode::ACCEPTED, json!({"check_id": check_id})),
                Err(failure) => error(&failure),
            }
        }
        (Method::GET, ["api", "bench", "cases", "check"]) => read(service, |service| service.check(None)).await,
        (Method::GET, ["api", "bench", "cases", "check", check_id]) => {
            let check_id = (*check_id).to_owned();
            read(service, move |service| service.check(Some(&check_id))).await
        }
        (Method::POST, ["api", "bench", "cases"]) => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Save {
                check_id: String,
            }
            let save: Save = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match tokio::task::spawn_blocking({
                let service = service.clone();
                move || service.save_case(&save.check_id)
            })
            .await
            {
                Ok(Ok(value)) => json_response(StatusCode::CREATED, value),
                Ok(Err(failure)) => error(&failure),
                Err(join) => error(&ServiceError::Io(join.to_string())),
            }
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
        (Method::POST, ["api", "bench", "runs", run_id, "competitors", competitor, action @ ("retry" | "drop")]) => {
            let lifted = if *action == "retry" { service.retry_competitor(run_id, competitor).await } else { service.drop_competitor(run_id, competitor).await };
            match lifted {
                Ok(()) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
                Err(failure) => error(&failure),
            }
        }
        (Method::POST, ["api", "bench", "runs", run_id, "continue"]) => {
            let Ok(bytes) = to_bytes(request.into_body(), MAX_BODY).await else {
                return detail(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", "corpo acima de 64 KiB", json!({}));
            };
            let body = match continue_body(&bytes) {
                Ok(body) => body,
                Err(message) => return detail(StatusCode::BAD_REQUEST, "bench_invalid_request", &message, json!({})),
            };
            match service.resume(run_id, body.max_usd).await {
                Ok(()) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
                Err(failure) => error(&failure),
            }
        }
        (method, ["api", "bench", "duels", rest @ ..]) => crate::duel::http::reply(service, method, rest, request).await,
        (method, ["api", "bench", "requests", rest @ ..]) => crate::duel::http::requests(service, method, rest, request).await,
        (_, ["api", "bench", "overview" | "competitors" | "estimate" | "draft" | "cases"] | ["api", "bench", "runs"] | ["api", "bench", "runs", _] | ["api", "bench", "runs", _, "execs", _])
        | (_, ["api", "bench", "runs", _, "stop" | "continue"] | ["api", "bench", "competitors", _])
        | (_, ["api", "bench", "runs", _, "competitors", _, "retry" | "drop"])
        | (_, ["api", "bench", "suites", "cases" | "case"] | ["api", "bench", "suites", "cases", "keep" | "drop-test"])
        | (_, ["api", "bench", "cases", "check"] | ["api", "bench", "cases", "check", _]) => {
            detail(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "método não aceito nesta rota", json!({}))
        }
        _ => detail(StatusCode::NOT_FOUND, "not_found", "rota desconhecida", json!({})),
    }
}

#[cfg(test)]
mod tests {
    use super::{ContinueRequest, continue_body};

    #[test]
    fn continue_takes_an_empty_body_or_a_new_cap() {
        assert_eq!(continue_body(b""), Ok(ContinueRequest::default()));
        assert_eq!(continue_body(b"{}"), Ok(ContinueRequest::default()));
        assert_eq!(continue_body(br#"{"max_usd": 12.5}"#), Ok(ContinueRequest { max_usd: Some(12.5) }));
        assert!(continue_body(br#"{"teto": 1}"#).is_err());
    }
}
