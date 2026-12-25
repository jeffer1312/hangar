//! O `project_doc_max_bytes` em que cabem as instruções copiadas do Claude.
use crate::Error;
use hangar_core::orq_codec::codec::ValueGuard;
use std::path::Path;

pub fn limit(codex_home: &Path) -> Result<serde_json::Value, Error> {
    let mut total = 0u128;
    for path in crate::projects::records(&codex_home.join(".hangar-instrucoes"))? {
        let record = ValueGuard(crate::files::object(&path)?);
        let source = record["fonte"]
            .as_str()
            .ok_or_else(|| Error::Invalid("Fonte de instruções inválida".into()))?;
        let source = Path::new(source);
        if source.is_file() {
            total += u128::from(std::fs::metadata(source)?.len()) + 1024;
        }
    }
    let path = codex_home.join("config.toml");
    let config = ValueGuard(if path.exists() {
        crate::toml::read(&path)?
    } else {
        serde_json::json!({})
    });
    let default = serde_json::json!(32768);
    let current = config.get("project_doc_max_bytes").unwrap_or(&default);
    let number = current
        .as_number()
        .map(ToString::to_string)
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| Error::Invalid("project_doc_max_bytes inválido".into()))?;
    let total = total.max(1048576).to_string();
    let maximum = if (number.len(), number.as_str()) > (total.len(), total.as_str()) {
        number
    } else {
        total
    };
    serde_json::from_str(&maximum).map_err(|error| Error::Invalid(error.to_string()))
}
