//! A chave conferida no provedor antes de gravar: errada, ela só apareceria no primeiro uso.
use std::time::Duration;

use serde_json::Value;

use super::{Error, Provider};

const TIMEOUT: Duration = Duration::from_secs(8);

/// O endereço que exige login em cada provedor conferido; os outros gravam direto.
const fn login_url(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Openrouter => Some("https://openrouter.ai/api/v1/key"),
        Provider::Openai => Some("https://api.openai.com/v1/models"),
        Provider::Groq => Some("https://api.groq.com/openai/v1/models"),
        Provider::Elevenlabs => Some("https://api.elevenlabs.io/v1/user"),
        Provider::Anthropic | Provider::Typesafe | Provider::Custom => None,
    }
}

/// Só a recusa do provedor impede a gravação; sem rede, a chave fica como a pessoa digitou.
pub(super) async fn check(provider: Provider, secret: &str, address: Option<&str>) -> Result<(), Error> {
    let Some(url) = login_url(provider) else { return Ok(()) };
    match ask(provider, secret, address.unwrap_or(url)).await {
        Ok((status, body)) if refused(status, &body) => Err(Error::Rejected),
        Ok(_) => Ok(()),
        Err(error) => {
            tracing::warn!(provider = provider.as_str(), error = %error.without_url(), "chave de API gravada sem conferir");
            Ok(())
        }
    }
}

async fn ask(provider: Provider, secret: &str, url: &str) -> reqwest::Result<(u16, String)> {
    // Sem redirect: um 30x levaria a chave a outro host.
    let client = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).user_agent("hangar/1.0").timeout(TIMEOUT).build()?;
    let request = client.get(url);
    let request = if provider == Provider::Elevenlabs { request.header("xi-api-key", secret) } else { request.bearer_auth(secret) };
    let response = request.send().await?;
    Ok((response.status().as_u16(), response.text().await?))
}

/// Só o 401: o 403 também sai por país, rede ou bloqueio, sem julgar a chave.
fn refused(status: u16, body: &str) -> bool {
    status == 401 && !lacks_permission(body)
}

/// Chave restrita: sem permissão para o que foi pedido aqui, ela ainda pode servir para o resto.
pub fn lacks_permission(body: &str) -> bool {
    let Ok(body) = serde_json::from_str::<Value>(body) else { return false };
    // `detail` no ElevenLabs, `error` nos outros.
    [&body["detail"], &body["error"]].into_iter().any(|problem| ["code", "status", "type", "message"].iter().any(|field| {
        problem[*field].as_str().is_some_and(|text| { let text = text.to_lowercase(); text.contains("permission") || text.contains("scope") })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_wrong_key_is_refused() {
        let invalid = r#"{"detail":{"type":"authentication_error","code":"unauthorized","message":"Invalid API key","status":"invalid_api_key"}}"#;
        let restricted = r#"{"detail":{"status":"missing_permissions","message":"The API key you used is missing the permission user_read"}}"#;
        let scope = r#"{"error":{"message":"You have insufficient permissions for this operation. Missing scopes: api.model.read."}}"#;
        assert!(refused(401, invalid) && refused(401, r#"{"error":{"message":"User not found.","code":401}}"#) && refused(401, ""));
        assert!(!refused(401, restricted) && !refused(401, scope));
        assert!(!refused(403, r#"{"error":{"message":"Forbidden"}}"#) && !refused(429, invalid) && !refused(500, "") && !refused(200, "{}"));
    }
}
