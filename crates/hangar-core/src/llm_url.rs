//! Endereço de um modelo compatível com a API da OpenAI e o destino do Jev, como a página Jev os grava.

use serde_json::Value;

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

/// O Claude a partir do 4.7 recusa `temperature` com erro 400; sem versão no nome, conta como novo.
pub fn accepts_temperature(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    let Some((_, version)) = model.split_once("claude") else { return true };
    // Número grande é a data da versão, não a versão.
    let mut numbers = version.split(|c: char| !c.is_ascii_alphanumeric()).filter_map(|part| part.parse::<u32>().ok()).filter(|n| *n < 100);
    numbers.next().is_some_and(|major| (major, numbers.next().unwrap_or(0)) < (4, 7))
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

/// `session` dispensa o auxiliar por API; sem escolha, ele vale quando há endereço ou chave gravados
/// (pela mesma regra de `saved`; só a chave basta ao Computer Use, que cai no CLIProxy padrão),
/// senão a dúvida volta para a sessão.
pub fn session_helps(get: impl Fn(&str) -> Value) -> bool {
    let text = |key: &str| get(key).as_str().map(str::trim).unwrap_or_default().to_owned();
    match text("jev_aux_mode").as_str() {
        "session" => true,
        "api" => false,
        _ => {
            let aux = ["jev_aux_base_url", "jev_aux_api_key", "jev_aux_modelo", "jev_aux_esforco"].iter().any(|k| !get(k).is_null());
            let (url, key) = if aux { ("jev_aux_base_url", "jev_aux_api_key") } else { ("jev_texto_base_url", "jev_texto_api_key") };
            text(url).is_empty() && text(key).is_empty()
        }
    }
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

    #[test]
    fn only_claude_before_4_7_and_other_vendors_accept_temperature() {
        for model in ["openai/gpt-oss-120b", "google/gemini-3.8-flash", "claude-haiku-4-5-20251001", "anthropic/claude-haiku-4.5", "claude-sonnet-4-20250514", "claude-3-5-haiku-latest"] {
            assert!(accepts_temperature(model), "{model}");
        }
        for model in ["claude-haiku-5-5", "anthropic/claude-haiku-5.5", "anthropic/claude-opus-5.6:nitro", "claude-opus-4-7", "Claude-Sonnet-5-6", "claude-haiku-latest"] {
            assert!(!accepts_temperature(model), "{model}");
        }
    }
}
