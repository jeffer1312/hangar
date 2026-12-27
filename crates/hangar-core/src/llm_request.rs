//! O que um provedor de modelo aceita no pedido e por que o recusa, em código fechado.

/// O Claude a partir do 4.7 recusa `temperature` com erro 400; sem versão no nome, conta como novo.
pub fn accepts_temperature(model: &str) -> bool {
    // O que vem antes da barra é o provedor ou a conta, que também pode ter número.
    let model = model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase();
    let Some((_, version)) = model.split_once("claude") else { return true };
    // Número grande é a data da versão, não a versão.
    let mut numbers = version.split(|c: char| !c.is_ascii_alphanumeric()).filter_map(|part| part.parse::<u32>().ok()).filter(|n| *n < 100);
    numbers.next().is_some_and(|major| (major, numbers.next().unwrap_or(0)) < (4, 7))
}

pub const BILLING: &str = "billing";
pub const PROMPT_TOO_LONG: &str = "prompt_too_long";
pub const MODEL_NOT_FOUND: &str = "model_not_found";
pub const PARAMETER_REFUSED: &str = "parameter_refused";
pub const REQUEST_INVALID: &str = "request_invalid";

/// Por que o provedor recusou o pedido em si, que repetir não conserta; `None` para o que pode passar sozinho. O texto
/// do erro só escolhe o código.
pub fn refusal(status: u16, body: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
    match status {
        402 => Some(BILLING),
        404 => Some(MODEL_NOT_FOUND),
        413 => Some(PROMPT_TOO_LONG),
        400 | 422 => Some(if says(&["credit balance", "insufficient credits", "purchase credits", "api usage limits"]) {
            BILLING
        } else if says(&["too long", "context limit", "context length", "context_length", "context window"]) {
            PROMPT_TOO_LONG
        } else if says(&["valid model", "invalid model", "model not found", "model_not_found"]) {
            MODEL_NOT_FOUND
        } else if says(&["temperature", "top_p", "top_k", "parameter", "extra inputs"]) {
            PARAMETER_REFUSED
        } else {
            REQUEST_INVALID
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_before_4_7_and_other_vendors_accept_temperature() {
        for model in ["openai/gpt-oss-120b", "google/gemini-3.8-flash", "claude-haiku-4-5-20251001", "anthropic/claude-haiku-4.5", "claude-sonnet-4-20250514", "claude-3-5-haiku-latest"] {
            assert!(accepts_temperature(model), "{model}");
        }
        for model in ["claude-haiku-5-5", "anthropic/claude-haiku-5.5", "anthropic/claude-opus-5.6:nitro", "claude-opus-4-7", "Claude-Sonnet-5-6", "claude-haiku-latest", "claude-200-2/claude-haiku-5-5"] {
            assert!(!accepts_temperature(model), "{model}");
        }
    }

    #[test]
    fn a_permanent_refusal_has_a_closed_reason() {
        let message = |text: &str| serde_json::json!({"type": "error", "error": {"type": "invalid_request_error", "message": text}}).to_string();
        for (status, text, reason) in [
            (400, "`temperature` is deprecated for this model.", PARAMETER_REFUSED),
            (400, "prompt is too long: 210000 tokens > 200000 maximum", PROMPT_TOO_LONG),
            (400, "x is not a valid model ID", MODEL_NOT_FOUND),
            (400, "Your credit balance is too low to access the Anthropic API.", BILLING),
            (400, "You have reached your specified API usage limits.", BILLING),
            (422, "roles must alternate", REQUEST_INVALID),
            (404, "", MODEL_NOT_FOUND),
            (413, "", PROMPT_TOO_LONG),
            (402, "", BILLING),
        ] {
            assert_eq!(refusal(status, message(text).as_bytes()), Some(reason), "{status} {text}");
        }
        for passing in [401, 403, 408, 429, 500, 529] {
            assert_eq!(refusal(passing, message("temperature").as_bytes()), None, "{passing}");
        }
    }
}
