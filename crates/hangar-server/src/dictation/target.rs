//! O destino do pedido: a sessão viva vira o contexto da conta dela.
use super::{context::{Context, account, read_json}, model::OrganizationRequest};
use crate::routes::AppState;
use hangar_api::session::SessionRow;
use serde_json::json;
use std::path::PathBuf;

pub async fn resolve(
    state: &AppState,
    request: &OrganizationRequest,
) -> Result<Context, &'static str> {
    let name = request
        .session
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or("dictation_target_missing")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.);
    let rows = state
        .list
        .discover(Some(now))
        .await
        .map_err(|_| "dictation_target_missing")?;
    let row = rows
        .iter()
        .find(|row| row.name == name)
        .ok_or("dictation_target_missing")?;
    for_row(state, row, request)
}

/// O contexto de uma linha já descoberta: quem tem a linha não paga outra descoberta.
pub fn for_row(
    state: &AppState,
    row: &SessionRow,
    request: &OrganizationRequest,
) -> Result<Context, &'static str> {
    let name = row.name.as_str();
    let generation = row.lifecycle_id.as_ref().or(row.jsonl.as_ref()).cloned();
    if request.generation.is_some() && request.generation != generation {
        return Err("dictation_target_changed");
    }
    if request.account.is_some() && request.account != row.conta {
        return Err("dictation_target_changed");
    }
    // Conta declarada que não se resolve nunca cai na conta padrão: seria outra assinatura.
    let home = if row.provider == "codex" {
        match (&row.codex_home, &row.conta) {
            (Some(home), _) => PathBuf::from(home),
            (None, None) => state.accounts.env.codex_default.clone(),
            (None, Some(_)) => return Err("dictation_harness_unsupported"),
        }
    } else if row.conta.is_none() {
        state.accounts.env.claude_base.clone()
    } else if row.engine.is_some() {
        // Motor roda no `~/.claude` base; a conta só vale quando aponta para uma pasta.
        crate::list::context::config_dir_of(row.conta.as_deref())
            .unwrap_or_else(|| state.accounts.env.claude_base.clone())
    } else {
        crate::list::context::config_dir_of(row.conta.as_deref())
            .ok_or("dictation_harness_unsupported")?
    };
    let mut context = account(&row.provider, &home, &state.accounts.env)?;
    context.generation = generation;
    context.session = Some(name.into());
    context.jsonl = row.jsonl.as_ref().map(PathBuf::from);
    if let Some(engine) = &row.engine {
        let source = state
            .accounts
            .env
            .base
            .get("CP_ENGINES_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| state.accounts.env.home.join(".claude/engines.json"));
        let engines = read_json(&source, "dictation_engines_unreadable")?;
        let data = engines
            .get(engine)
            .filter(|e| e.is_object())
            .ok_or("dictation_harness_unsupported")?;
        let key = data["api_key"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("dictation_organization_failed")?;
        let url = data["base_url"]
            .as_str()
            .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
            .ok_or("dictation_organization_failed")?;
        context.env.insert("ANTHROPIC_API_KEY".into(), key.into());
        context.env.insert("ANTHROPIC_BASE_URL".into(), url.into());
        let mut data = data.clone();
        if let Some(account) = row.engine_account.as_deref()
            && row.conta.as_deref().is_some_and(|c| c.starts_with("cliproxy:"))
        {
            // Conta que só existe no proxy: credencial e prefixo vêm do próprio proxy, sem raiz Codex.
            let entry = crate::engines::proxy::resolve(&state.accounts, account, None).map_err(|error| {
                tracing::warn!(session = name, account, error = %error,"conta do proxy da organização do ditado não resolvida");
                "dictation_organization_failed"
            })?;
            let prefix = entry["prefix"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| {
                tracing::warn!(session = name, account, "conta do proxy sem prefixo para a organização do ditado");
                "dictation_organization_failed"
            })?;
            data["dictation_prefix"] = json!(prefix);
            context.engine = Some(data);
            return Ok(context);
        }
        if row.engine_account.is_some() {
            let home = row
                .conta
                .as_deref()
                .and_then(|id| id.strip_prefix("codex:"))
                .map(PathBuf::from)
                .ok_or("dictation_harness_unsupported")?;
            let auth = read_json(&home.join("auth.json"), "dictation_account_auth_unreadable")?;
            let id = auth["tokens"]["account_id"]
                .as_str()
                .ok_or("dictation_organization_failed")?;
            let mut matches = Vec::new();
            let user_home = &state.accounts.env.home;
            let proxy_dir = hangar_cliproxy_setup::config::accounts_dir(user_home,
                hangar_cliproxy_setup::config::read(user_home).ok().flatten().as_ref());
            for file in std::fs::read_dir(proxy_dir)
                .map_err(|_| "dictation_organization_failed")?
            {
                let file = file.map_err(|_| "dictation_organization_failed")?;
                if file.path().extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                if file
                    .file_type()
                    .map_err(|_| "dictation_organization_failed")?
                    .is_symlink()
                {
                    return Err("dictation_organization_failed");
                }
                let credential =
                    read_json(&file.path(), "dictation_proxy_credential_unreadable")?;
                if credential["type"] == "codex"
                    && credential["account_id"].as_str() == Some(id)
                    && credential["disabled"].as_bool() != Some(true)
                {
                    matches.push(credential);
                }
            }
            if matches.len() != 1 {
                return Err("dictation_organization_failed");
            }
            let prefix = matches[0]["prefix"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
                })
                .ok_or("dictation_organization_failed")?;
            data["dictation_prefix"] = json!(prefix);
        }
        context.engine = Some(data);
    }
    Ok(context)
}
