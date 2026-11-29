//! Adapta as falhas de formulário ao erro usado pelo armazenamento e pelas rotas.
use super::store::{Failure, Result};
use serde_json::Value;

pub(super) fn failure(error: hangar_guest_schema::Failure) -> Failure {
    Failure {
        os_error: None,
        status: error.status,
        body: error.body,
    }
}

pub fn invalid(
    field: &str,
    kind: &str,
    message: &str,
    input: Value,
    ctx: Option<Value>,
) -> Failure {
    failure(hangar_guest_schema::invalid(
        field, kind, message, input, ctx,
    ))
}

pub fn text(body: &Value, key: &str, min: usize, max: usize) -> Result<String> {
    hangar_guest_schema::text(body, key, min, max).map_err(failure)
}

pub fn boolean(body: &Value, key: &str, default: bool) -> Result<bool> {
    hangar_guest_schema::boolean(body, key, default).map_err(failure)
}

pub fn value_error(key: &str, input: Value, message: &str) -> Failure {
    failure(hangar_guest_schema::value_error(key, input, message))
}

pub fn guest_settings(body: &Value) -> Result<(String, bool, bool)> {
    hangar_guest_schema::guest_settings(body).map_err(failure)
}

pub fn forbid_extra(body: &Value, keys: &[&str]) -> Result<()> {
    hangar_guest_schema::forbid_extra(body, keys).map_err(failure)
}
