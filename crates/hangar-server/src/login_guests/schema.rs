//! Adapta as falhas de formulário ao erro usado pelas rotas de convidados.
pub(super) use hangar_guest_schema::base64_bytes;

pub fn validate(name: &str, body: &serde_json::Value) -> super::store::Result<serde_json::Value> {
    hangar_guest_schema::validate(name, body).map_err(super::validation::failure)
}
