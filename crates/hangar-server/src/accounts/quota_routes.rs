//! `GET /api/cotas` e `GET /api/cotas/sugestao`: as cotas do serviço de contas com prazo, para as telas.
use super::{
    catalog::AccountError,
    http::{Json, bridge},
    quotas::{CLIENT_DEADLINE, now, suggestion},
};
use axum::{
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::sync::Arc;

fn response(result: Result<Value, AccountError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => super::http::error(error),
    }
}

pub async fn public(state: Arc<crate::routes::AppState>, request: Request) -> Response {
    let suggestion_only = request.uri().path().ends_with("/sugestao");
    let query: std::collections::HashMap<String, String> =
        form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let force = match crate::query::bool_param(&query, "forcar") {
        Ok(force) => force,
        Err(response) => return *response,
    };
    let bridge = match bridge(&state) {
        Ok(bridge) => bridge,
        Err(error) => return response(Err(error)),
    };
    let start = std::time::Instant::now();
    // Só o Atualizar roda o agy: a pílula do nativo relê esta lista sozinha.
    if force { state.accounts.refresh_agy_on_request(true).await; }
    let deadline = CLIENT_DEADLINE.saturating_sub(start.elapsed());
    let (result, late) = state.accounts.quotas_within(Some(bridge), force, deadline, None).await;
    if late {
        state.diag.report_with("rust.quota_sources_partial", "cotas", "quota_deadline",
            "cotas passaram do prazo; a resposta sai com o cache e a leitura segue", state.accounts.quotas_late_fields(CLIENT_DEADLINE));
    }
    // Contas desligadas da troca automática: a sugestão as pula e a lista as marca (`limit_switch_off`), para as
    // telas não as escolherem no lugar de uma conta cheia. Configuração ilegível: sem sugestão e nada marcado.
    let off = state.accounts.switched_off_accounts().await;
    let is_off = |row: &Value, off: &[String]| row["id"].as_str().is_some_and(|id| off.contains(&hangar_limit_switch::spent_key(id)));
    if suggestion_only {
        let Some(off) = off else {
            return (StatusCode::NOT_FOUND, Json(json!({"detail":"troca-automatica-ilegivel"}))).into_response();
        };
        return match result {
            Ok(rows) => match rows.as_array().and_then(|rows| {
                let rows: Vec<Value> = rows.iter().filter(|row| !is_off(row, &off)).cloned().collect();
                suggestion(&rows, now())
            }) {
                Some(value) => Json(value).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    Json(json!({"detail":"sem-conta-legivel"})),
                )
                    .into_response(),
            },
            Err(error) => response(Err(error)),
        };
    }
    let result = result.map(|mut rows| {
        if let (Some(off), Some(list)) = (&off, rows.as_array_mut()) {
            for row in list.iter_mut().filter(|row| is_off(row, off)) { row["limit_switch_off"] = json!(true); }
        }
        rows
    });
    response(result)
}
