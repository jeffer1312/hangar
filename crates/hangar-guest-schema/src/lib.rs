//! Esquemas e validação dos formulários publicados, sem estado ou transporte HTTP.
#![forbid(unsafe_code)]

mod schema;
mod validation;

pub use schema::{base64_bytes, validate};
pub use validation::{boolean, forbid_extra, guest_settings, invalid, text, value_error};

/// Falha de validação com o status e os detalhes publicados pelo formulário.
#[derive(Debug, Clone)]
pub struct Failure {
    pub status: u16,
    pub body: serde_json::Value,
}

pub type Result<T> = std::result::Result<T, Failure>;

fn object<const N: usize>(entries: [(&str, serde_json::Value); N]) -> serde_json::Value {
    serde_json::Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
