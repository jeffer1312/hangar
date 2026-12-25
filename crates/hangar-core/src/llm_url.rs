//! Endereço de um modelo compatível com a API da OpenAI e o destino do Jev, como a página Jev os grava.

pub const TYPESAFE_URL: &str = "https://api.typesafe.ai/v1/systemone";
pub const TYPESAFE_MODEL: &str = "jev-latest";
pub const OPENROUTER_URL: &str = "https://openrouter.ai/api/alpha/decisions";
pub const OPENROUTER_MODEL: &str = "~typesafe/jev-latest";

/// O `sem_chat_completions` do Python: tira o `/chat/completions` e a barra final do caminho. A query
/// pertence ao endpoint, depois do caminho da operação, e fica.
pub fn base_url(value: &str) -> String {
    let split = value.find(['?', '#']).unwrap_or(value.len());
    let path = value[..split].trim_end_matches('/');
    format!("{}{}", path.strip_suffix("/chat/completions").unwrap_or(path), &value[split..])
}

pub fn is_openrouter(key: &str, endpoint: Option<&str>) -> bool {
    match endpoint.map(str::trim).filter(|v| !v.is_empty()) {
        Some(endpoint) => endpoint.contains("openrouter.ai"),
        None => key.trim().starts_with("sk-or-"),
    }
}

/// Endereço e modelo efetivos, pela regra do destino que o CLAUDE.md lista com as outras cópias. No
/// OpenRouter, `typesafe/jev-latest` ganha o `~` do apelido, sem o qual ele responde "does not exist".
pub fn destination(key: &str, endpoint: Option<&str>, model: Option<&str>) -> (Option<String>, Option<String>) {
    let (endpoint, model) = (endpoint.map(str::trim).filter(|v| !v.is_empty()), model.map(str::trim).filter(|v| !v.is_empty()));
    if is_openrouter(key, endpoint) {
        let mut model = model.unwrap_or(OPENROUTER_MODEL).to_owned();
        if model.starts_with("typesafe/") && model.ends_with("-latest") { model.insert(0, '~'); }
        return (Some(endpoint.unwrap_or(OPENROUTER_URL).to_owned()), Some(model));
    }
    (Some(endpoint.unwrap_or(TYPESAFE_URL).to_owned()), Some(model.unwrap_or(TYPESAFE_MODEL).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_keeps_the_query() {
        assert_eq!(base_url("http://x/v1/chat/completions"), "http://x/v1");
        assert_eq!(base_url("https://a.b/v1/chat/completions/?x=1"), "https://a.b/v1?x=1");
        assert_eq!(base_url("http://x/v1/"), "http://x/v1");
    }
}
