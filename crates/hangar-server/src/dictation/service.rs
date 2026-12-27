use super::{guards, model::*, prompts};
use serde_json::{Value, json};

pub async fn organize_started(
    state: &crate::routes::AppState,
    request: OrganizationRequest,
    config: &OrganizationConfig,
    started: tokio::time::Instant,
) -> OrganizationResult {
    let saved = match config.ditado_estilo.as_str() {
        "limpar" => DictationStyle::Clean,
        "briefing" => DictationStyle::Briefing,
        _ => DictationStyle::Prose,
    };
    let deadline = started
        + request
            .style
            .unwrap_or(saved)
            .effective(request.raw.trim())
            .timeout();
    organize_before_deadline(state, request, config, deadline).await
}

async fn organize_before_deadline(
    state: &crate::routes::AppState,
    request: OrganizationRequest,
    config: &OrganizationConfig,
    deadline: tokio::time::Instant,
) -> OrganizationResult {
    let mode = request
        .mode
        .unwrap_or_else(|| OrganizationMode::saved(&config.dictation_organization_mode));
    let mut original = OrganizationResult::original(request.raw.clone(), mode);
    if mode == OrganizationMode::None {
        return original;
    }
    let raw = original.raw.trim();
    if raw.is_empty() || raw.starts_with('/') || raw.split_whitespace().count() < 5 {
        return original;
    }
    let saved = match config.ditado_estilo.as_str() {
        "limpar" => DictationStyle::Clean,
        "briefing" => DictationStyle::Briefing,
        _ => DictationStyle::Prose,
    };
    let style = request.style.unwrap_or(saved).effective(raw);
    if request
        .include_recent_messages
        .unwrap_or(config.dictation_include_recent_messages)
        && request.session.is_some()
    {
        if !request.harness_allowed {
            return original.failed(
                "dictation_context_unavailable",
                "O contexto da conversa não está autorizado; a transcrição foi preservada.",
            );
        }
        match tokio::time::timeout_at(deadline, super::references::read(state,&request)).await {
            Ok(Ok(references))=>original.recent_messages=Some(references),
            Ok(Err(code))=>return original.failed(code,"Não foi possível ler a referência de grafia da conversa; a transcrição foi preservada."),
            Err(_)=>return original.failed("dictation_organization_timeout", super::harness::detail("dictation_organization_timeout")),
        }
    }
    let raw = original.raw.trim();
    if mode == OrganizationMode::Harness {
        if !request.harness_allowed {
            return original.failed("dictation_harness_unauthorized","A organização pela conta do harness é exclusiva do dono; foi mantida a transcrição original.");
        }
        return super::harness::organize(state, &request, config, style, original, deadline).await;
    }
    let briefing =
        style == DictationStyle::Briefing && !config.llm_briefing_base_url.trim().is_empty();
    let (url, key, model) = if briefing {
        (
            &config.llm_briefing_base_url,
            &config.llm_briefing_api_key,
            &config.llm_briefing_model,
        )
    } else {
        (&config.llm_base_url, &config.llm_api_key, &config.llm_model)
    };
    if key.trim().is_empty() {
        return original.failed("dictation_api_key_missing", "Configure a chave da API de organização em Configurações → Voz; foi mantida a transcrição original.");
    }
    let (endpoint, model) = external_target(url, model);
    let system_prompt = prompts::with_references(style, original.recent_messages.as_deref());
    let output = match send_external_chat(state, config, endpoint, key, model, &system_prompt, raw, deadline).await {
        Ok(output) => output,
        Err((code, status)) => return external_failed(original, code, status),
    };
    let output = guards::normalized(&output);
    if let Err(detail) = guards::validate(raw, &output, style) {
        return original.failed("dictation_output_rejected", detail);
    }
    let applied = if output == original.raw {
        "cru"
    } else {
        style.id()
    };
    OrganizationResult {
        text: output,
        estilo_aplicado: applied.into(),
        ..original
    }
}

/// Executa um prompt curto na API externa configurada em `OrganizationConfig` (`llm_*`), sob as
/// mesmas vagas (`dictation_slots`) e regras de timeout/tamanho da organização do ditado.
pub(crate) async fn run_external_prompt(
    state: &crate::routes::AppState,
    config: &OrganizationConfig,
    system_prompt: &str,
    input: &str,
    timeout: std::time::Duration,
) -> Result<String, &'static str> {
    let key = config.llm_api_key.trim();
    if key.is_empty() {
        return Err("dictation_api_key_missing");
    }
    let (endpoint, model) = external_target(&config.llm_base_url, &config.llm_model);
    let deadline = tokio::time::Instant::now() + timeout;
    send_external_chat(state, config, endpoint, key, model, system_prompt, input, deadline)
        .await
        .map_err(|(code, _)| code)
}

/// Endereço e modelo da API externa, com os padrões quando a configuração está vazia: o ditado e os pedidos
/// curtos (nome, descrição) caem no mesmo destino.
fn external_target<'a>(url: &'a str, model: &'a str) -> (&'a str, &'a str) {
    let (url, model) = (url.trim(), model.trim());
    (
        if url.is_empty() { "https://api.groq.com/openai/v1" } else { url },
        if model.is_empty() { "openai/gpt-oss-120b" } else { model },
    )
}

const EXTERNAL_BODY_LIMIT: usize = 1024 * 1024;

fn external_body(effort: &str, endpoint: &str, model: &str, system_prompt: &str, input: &str) -> Value {
    let mut body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": input}
        ]
    });
    if hangar_core::llm_request::accepts_temperature(model) {
        body["temperature"] = json!(0);
    }
    if !effort.is_empty() {
        body["reasoning_effort"] = json!(effort);
    }
    if openrouter_by_throughput(endpoint, model) {
        body["provider"] = json!({"sort": "throughput"});
    }
    body
}

async fn send_external_chat(
    state: &crate::routes::AppState,
    config: &OrganizationConfig,
    endpoint: &str,
    key: &str,
    model: &str,
    system_prompt: &str,
    input: &str,
    deadline: tokio::time::Instant,
) -> Result<String, (&'static str, Option<u16>)> {
    let body = external_body(&config.llm_reasoning_effort, endpoint, model, system_prompt, input);
    let client = crate::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ("dictation_organization_failed", None))?;
    let _slot = state
        .dictation_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ("dictation_busy", None))?;
    let timeout = deadline.saturating_duration_since(tokio::time::Instant::now());
    if timeout.is_zero() {
        return Err(("dictation_organization_timeout", None));
    }
    let response = client
        .post(format!("{}/chat/completions", endpoint.trim_end_matches('/')))
        .bearer_auth(key)
        .header("content-type", "application/json")
        .header("user-agent", "hangar/1.0")
        .body(body.to_string())
        .timeout(timeout)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() { ("dictation_organization_timeout", None) } else { ("dictation_api_unreachable", None) }
        })?;
    let status = response.status().as_u16();
    match status {
        200..=299 => {}
        401 | 403 => return Err(("dictation_api_auth_rejected", Some(status))),
        429 => return Err(("dictation_api_rate_limited", Some(status))),
        _ => {
            // Só estes dois dizem o motivo no corpo; o resto não espera por ele.
            let body = if matches!(status, 400 | 422) { refusal_body(response, deadline).await } else { Vec::new() };
            return Err((hangar_core::llm_request::refusal(status, &body).unwrap_or("dictation_api_unavailable"), Some(status)));
        }
    }
    let bytes = read_limited_body(response, EXTERNAL_BODY_LIMIT, deadline, status).await?;
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|value| value.pointer("/choices/0/message/content").and_then(Value::as_str).map(str::to_owned))
        .ok_or(("dictation_api_invalid_response", Some(status)))
}

/// O começo do erro basta para escolher o código; leitura que falha deixa o status decidir.
async fn refusal_body(mut response: reqwest::Response, deadline: tokio::time::Instant) -> Vec<u8> {
    let deadline = deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(5));
    let mut body = Vec::new();
    while body.len() < 8192 && let Ok(Ok(Some(chunk))) = tokio::time::timeout_at(deadline, response.chunk()).await {
        body.extend_from_slice(&chunk);
    }
    body
}

async fn read_limited_body(
    mut response: reqwest::Response,
    limit: usize,
    deadline: tokio::time::Instant,
    status: u16,
) -> Result<Vec<u8>, (&'static str, Option<u16>)> {
    if response.content_length().is_some_and(|len| len > limit as u64) {
        return Err(("dictation_api_invalid_response", Some(status)));
    }
    let mut buf = Vec::new();
    loop {
        let chunk = match tokio::time::timeout_at(deadline, response.chunk()).await {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => return Ok(buf),
            Ok(Err(error)) if error.is_timeout() => return Err(("dictation_organization_timeout", None)),
            Ok(Err(_)) => return Err(("dictation_api_unreachable", Some(status))),
            Err(_) => return Err(("dictation_organization_timeout", None)),
        };
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(("dictation_api_invalid_response", Some(status)));
        }
        buf.extend_from_slice(&chunk);
    }
}

fn external_failed(original: OrganizationResult, code: &str, status: Option<u16>) -> OrganizationResult {
    match code {
        "dictation_busy" | "dictation_organization_timeout" => original.failed(code, super::harness::detail(code)),
        "dictation_organization_failed" => original.failed(
            code,
            "Não foi possível iniciar a organização; foi mantida a transcrição original.",
        ),
        _ => {
            // Só a causa e o status vão ao diário: nunca a chave nem a transcrição.
            tracing::warn!(code, status, "API externa de organização do ditado falhou");
            // A tela não separa por que o pedido foi recusado: o motivo fica no diário.
            let code = if code.starts_with("dictation_") { code } else { "dictation_api_unavailable" };
            let detail = match code {
                "dictation_api_auth_rejected" => "A API de organização recusou a chave configurada; foi mantida a transcrição original.",
                "dictation_api_rate_limited" => "A API de organização atingiu o limite de uso; foi mantida a transcrição original.",
                "dictation_api_unavailable" => "A API de organização respondeu com erro; foi mantida a transcrição original.",
                "dictation_api_unreachable" => "Não foi possível conectar à API de organização; foi mantida a transcrição original.",
                _ => "A API de organização não devolveu texto válido; foi mantida a transcrição original.",
            };
            original.failed(code, detail)
        }
    }
}

/// Sem ordem, o OpenRouter escolhe o provedor pelo preço e cai em quem leva 10x mais. Sufixo no modelo
/// (`:nitro`, `:floor`) é escolha da pessoa e vence.
fn openrouter_by_throughput(endpoint: &str, model: &str) -> bool {
    reqwest::Url::parse(endpoint).ok().is_some_and(|url| url.host_str() == Some("openrouter.ai")) && !model.contains(':')
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_new_claude_gets_no_temperature() {
        let body = |model: &str| super::external_body("", "https://api.anthropic.com/v1", model, "s", "p");
        assert!(body("claude-haiku-5-5").get("temperature").is_none());
        assert_eq!(body("claude-haiku-4-5")["temperature"], 0);
    }

    #[test]
    fn openrouter_without_suffix_asks_for_throughput() {
        assert!(super::openrouter_by_throughput("https://openrouter.ai/api/v1", "openai/gpt-oss-120b"));
        assert!(!super::openrouter_by_throughput("https://openrouter.ai/api/v1", "openai/gpt-oss-120b:floor"));
        assert!(!super::openrouter_by_throughput("https://api.groq.com/openai/v1", "openai/gpt-oss-120b"));
    }
}
