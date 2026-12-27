//! Consultas locais para consumidores que precisam de fatos antes de o servidor abrir a porta.
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::process::ExitCode;

pub fn wrong_method(method: &axum::http::Method, path: &str, query: Option<&str>) -> Option<axum::response::Response> {
    use axum::http::{Method, StatusCode, header};
    if crate::orchestration::matches(method, path) || crate::provider_models::matches(method, path)
        || crate::provider_models::catalog_request(method, path, query) || crate::omp_sync::matches(method, path) {
        return None;
    }
    let allowed = crate::provider_models::allowed_method(path, query).or_else(|| {
        [Method::GET, Method::PUT, Method::POST, Method::DELETE].into_iter()
            .find(|method| crate::orchestration::matches(method, path) || crate::omp_sync::matches(method, path))
    })?;
    let mut response = crate::session_write::json_response(StatusCode::METHOD_NOT_ALLOWED, json!({"detail":"Method Not Allowed"}));
    response.headers_mut().insert(header::ALLOW, allowed.as_str().parse().ok()?);
    Some(response)
}

fn input() -> Result<Value, String> {
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes).map_err(|_| "provider_input_unreadable")?;
    std::str::from_utf8(&bytes).ok().and_then(crate::orchestration::codec::loads).ok_or_else(|| "provider_input_invalid".into())
}

fn dispatch(args: &[String], value: &Value) -> Result<Value, String> {
    let operation = args.first().ok_or("orq_operation_missing")?;
    crate::orchestration::command(operation, value)
}

pub fn cli(args: &[String]) -> ExitCode {
    let result = input().and_then(|value| dispatch(args, &value));
    let (code, value) = match result {
        Ok(result) => (ExitCode::SUCCESS, json!({"ok": true, "result": result})),
        Err(message) => (ExitCode::from(2), json!({"ok": false, "error": message})),
    };
    if writeln!(std::io::stdout().lock(), "{}", crate::orchestration::codec::dumps(&value, false)).is_err() { return ExitCode::from(1); }
    code
}
