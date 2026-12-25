//! Uma chamada curta, sem histórico, ferramentas ou customizações da sessão principal.
use super::{
    catalog,
    context::Context,
    guards,
    model::*,
    process::limited_output_guarded,
    prompts,
};
use crate::routes::AppState;
use serde_json::{Value, json};

pub fn detail(code: &str) -> &'static str {
    match code {
        "dictation_target_missing" => {
            "A conversa de destino não está disponível; a transcrição foi preservada."
        }
        "dictation_target_changed" => {
            "A conversa de destino foi recriada ou mudou durante o ditado; a transcrição foi preservada."
        }
        "dictation_harness_unsupported" => {
            "O harness ou a conta da conversa não oferece organização mínima nesta versão; a transcrição foi preservada."
        }
        "dictation_model_unavailable" => {
            "O modelo de organização escolhido não está disponível nesta conta; a transcrição foi preservada."
        }
        "dictation_organization_timeout" => {
            "A organização excedeu o prazo; a transcrição foi preservada."
        }
        "dictation_cli_missing" => {
            "O executável do harness não está disponível neste servidor; a transcrição foi preservada."
        }
        "dictation_context_unavailable" => {
            "Não foi possível ler a referência de grafia da conversa; a transcrição foi preservada."
        }
        "dictation_account_busy" => {
            "A conta da conversa está sendo alterada; a transcrição foi preservada. Tente organizar novamente após a alteração."
        }
        "dictation_catalog_unavailable" | "dictation_catalog_rate_limited" => {
            "O catálogo da conta não está disponível agora; a transcrição foi preservada."
        }
        "dictation_cli_incompatible" => {
            "Esta versão do CLI não oferece o isolamento exigido para organizar o ditado; a transcrição foi preservada."
        }
        "dictation_catalog_timeout" => {
            "O catálogo da conta demorou demais para responder; a transcrição foi preservada."
        }
        "dictation_busy" => {
            "As vagas de organização do ditado estão ocupadas; a transcrição foi preservada. Tente novamente."
        }
        "dictation_settings_unreadable" => {
            "O settings.json da conta não pôde ser lido; a transcrição foi preservada."
        }
        "dictation_engines_unreadable" => {
            "O engines.json não pôde ser lido; a transcrição foi preservada."
        }
        "dictation_account_auth_unreadable" => {
            "O auth.json da conta do motor não pôde ser lido; a transcrição foi preservada."
        }
        "dictation_proxy_credential_unreadable" => {
            "Uma credencial do CLIProxyAPI não pôde ser lida; a transcrição foi preservada."
        }
        _ => "Não foi possível organizar pelo harness da conversa; a transcrição foi preservada.",
    }
}

pub async fn organize(
    state: &AppState,
    request: &OrganizationRequest,
    config: &OrganizationConfig,
    style: DictationStyle,
    original: OrganizationResult,
    deadline: tokio::time::Instant,
) -> OrganizationResult {
    tokio::time::timeout_at(
        deadline,
        organize_before_deadline(state, request, config, style, original.clone(), deadline),
    )
    .await
    .unwrap_or_else(|_| {
        original.failed(
            "dictation_organization_timeout",
            detail("dictation_organization_timeout"),
        )
    })
}

async fn organize_before_deadline(
    state: &AppState,
    request: &OrganizationRequest,
    config: &OrganizationConfig,
    style: DictationStyle,
    original: OrganizationResult,
    deadline: tokio::time::Instant,
) -> OrganizationResult {
    let context = match super::target::resolve(state, request).await {
        Ok(context) => context,
        Err(code) => return original.failed(code, detail(code)),
    };
    let model = request
        .model
        .as_deref()
        .unwrap_or(if context.provider == "claude" {
            &config.dictation_claude_model
        } else {
            &config.dictation_codex_model
        });
    if model.is_empty() {
        return original.failed(
            "dictation_model_unavailable",
            detail("dictation_model_unavailable"),
        );
    }
    let models = match state
        .dictation_models
        .get_context(&state.accounts, &state.dictation_slots, &context, false)
        .await
    {
        Ok((models, _)) => models,
        Err(code) => return original.failed(code, detail(code)),
    };
    if !models.iter().any(|m| m["id"].as_str() == Some(model)) {
        return original.failed(
            "dictation_model_unavailable",
            detail("dictation_model_unavailable"),
        );
    }
    let raw = original.raw.trim();
    let output = match run_with_budget(
        state,
        &context,
        model,
        style,
        raw,
        original.recent_messages.as_deref(),
        deadline,
    )
    .await
    {
        Ok(output) => guards::normalized(&output),
        Err(code) => return original.failed(code, detail(code)),
    };
    if let Err(detail) = guards::validate(raw, &output, style) {
        return original.failed("dictation_output_rejected", detail);
    }
    let current = match super::target::resolve(state, request).await {
        Ok(current) => current,
        Err(code) => return original.failed(code, detail(code)),
    };
    if current.generation != context.generation
        || current.home != context.home
        || current.provider != context.provider
    {
        return original.failed(
            "dictation_target_changed",
            detail("dictation_target_changed"),
        );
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

pub async fn run(
    state: &AppState,
    context: &Context,
    model: &str,
    style: DictationStyle,
    raw: &str,
    references: Option<&[ReferenceMessage]>,
) -> Result<String, &'static str> {
    run_with_budget(
        state,
        context,
        model,
        style,
        raw,
        references,
        tokio::time::Instant::now() + style.timeout(),
    )
    .await
}

async fn run_with_budget(
    state: &AppState,
    context: &Context,
    model: &str,
    style: DictationStyle,
    raw: &str,
    references: Option<&[ReferenceMessage]>,
    deadline: tokio::time::Instant,
) -> Result<String, &'static str> {
    run_prompt_until(
        state,
        context,
        model,
        None,
        &prompts::with_references(style, references),
        raw,
        deadline,
    )
    .await
}

/// O mesmo executor com outro prompt de sistema; quem chama confere a saída (sem `guards::validate`,
/// que é do texto do ditado). `effort` só vale no Claude; `None` = o padrão do modelo.
pub async fn run_prompt(
    state: &AppState,
    context: &Context,
    model: &str,
    effort: Option<&str>,
    system_prompt: &str,
    input: &str,
    timeout: std::time::Duration,
) -> Result<String, &'static str> {
    run_prompt_until(
        state,
        context,
        model,
        effort,
        system_prompt,
        input,
        tokio::time::Instant::now() + timeout,
    )
    .await
}

async fn run_prompt_until(
    state: &AppState,
    context: &Context,
    model: &str,
    effort: Option<&str>,
    system_prompt: &str,
    input: &str,
    deadline: tokio::time::Instant,
) -> Result<String, &'static str> {
    if tokio::time::Instant::now() >= deadline {
        return Err("dictation_organization_timeout");
    }
    // Recusa em vez de enfileirar, como a transcrição: o prazo da tentativa já está correndo.
    let _slot = state
        .dictation_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| "dictation_busy")?;
    let guard = std::sync::Arc::new(account_guard(state, context)?);
    let (command, directory) = build_command_with_prompt(state, context, model, effort, system_prompt)?;
    let budget = deadline.saturating_duration_since(tokio::time::Instant::now());
    if budget.is_zero() {
        return Err("dictation_organization_timeout");
    }
    let bytes = limited_output_guarded(command, directory, input, budget, Some(guard)).await?;
    parse_output(&bytes, context.provider == "claude")
}

pub fn account_guard(
    state: &AppState,
    context: &Context,
) -> Result<crate::accounts::AccountGuard, &'static str> {
    use crate::accounts::{AccountKey, GuardMode, Provider};
    let key = AccountKey::new(
        if context.provider == "claude" {
            Provider::Claude
        } else {
            Provider::Codex
        },
        &context.home,
    )
    .map_err(|_| "dictation_target_missing")?;
    state
        .accounts
        .locks
        .try_acquire(&key, GuardMode::Shared)
        .map_err(|_| "dictation_account_busy")
}

pub fn build_command(
    state: &AppState,
    context: &Context,
    model: &str,
    style: DictationStyle,
    references: Option<&[ReferenceMessage]>,
) -> Result<(tokio::process::Command, tempfile::TempDir), &'static str> {
    build_command_with_prompt(
        state,
        context,
        model,
        None,
        &prompts::with_references(style, references),
    )
}

pub fn build_command_with_prompt(
    state: &AppState,
    context: &Context,
    model: &str,
    effort: Option<&str>,
    system_prompt: &str,
) -> Result<(tokio::process::Command, tempfile::TempDir), &'static str> {
    let directory = tempfile::tempdir().map_err(|_| "dictation_organization_failed")?;
    let mut command = if context.provider == "claude" {
        state
            .accounts
            .claude_command()
            .ok_or("dictation_cli_missing")?
    } else {
        state
            .accounts
            .codex_command()
            .ok_or("dictation_cli_missing")?
    };
    let mut environment = context.env.clone();
    // Somente os leitores explicitamente pedidos podem usar a autenticação da conta.
    if context.provider == "claude" {
        command
            .args([
                "-p",
                "--safe-mode",
                "--no-session-persistence",
                "--tools",
                "",
                "--disable-slash-commands",
                "--setting-sources",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
                "--output-format",
                "json",
                "--model",
                model,
            ]);
        if let Some(effort) = crate::memory::claude_models::accepted_effort(|| state.dictation_models.last_claude(&state.accounts), model, effort) {
            command.args(["--effort", effort]);
        }
        // As referências da conversa ficam fora do argv, que qualquer usuário lê no `ps`.
        let prompt = directory.path().join("system-prompt.txt");
        private_file(&prompt, system_prompt)?;
        command.arg("--system-prompt-file").arg(prompt);
        if !context.settings.as_object().is_none_or(|m| m.is_empty()) {
            let file = directory.path().join("auth-settings.json");
            private_file(&file, &context.settings.to_string())?;
            command.arg("--settings").arg(file);
        }
        environment.insert("CLAUDE_CODE_DISABLE_BUNDLED_SKILLS".into(), "1".into());
        environment.insert("ENABLE_TOOL_SEARCH".into(), "false".into());
        environment.insert("CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS".into(), "1".into());
    } else {
        command.args([
            "exec",
            "--ignore-user-config",
            "--ignore-rules",
            "--ephemeral",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--json",
            "--model",
            model,
        ]);
        catalog::codex_overrides(&mut command);
        let file = directory.path().join("instructions.txt");
        private_file(&file, system_prompt)?;
        command.arg("-c").arg(format!(
            "model_instructions_file={}",
            json!(file.to_string_lossy())
        ));
        command.arg("-c").arg(format!(
            "log_dir={}",
            json!(directory.path().join("logs").to_string_lossy())
        ));
        command.arg("-c").arg(format!(
            "sqlite_home={}",
            json!(directory.path().join("state").to_string_lossy())
        ));
        command.args(["-c", r#"history.persistence="none""#]);
        codex_account_overrides(&mut command, state, context, &mut environment)?;
        command.arg("-");
    }
    command.env_clear().envs(environment);
    Ok((command, directory))
}

/// O login e o provedor da conta Codex que o `--ignore-user-config` deixaria de fora: o armazenamento da credencial e
/// o `model_provider` com as chaves dele. Credencial literal vai em `environment`, nunca no argv.
pub(crate) fn codex_account_overrides(
    command: &mut tokio::process::Command,
    state: &AppState,
    context: &Context,
    environment: &mut std::collections::BTreeMap<String, String>,
) -> Result<(), &'static str> {
    let stored = catalog::codex_configuration(&context.home)?;
    catalog::codex_auth_override(command, &state.accounts, context, &stored)?;
    if let Some(provider) = stored
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .filter(|p| *p != "openai")
    {
        // O nome entra como chave TOML no `-c`; fora deste alfabeto mudaria a chave.
        if provider.is_empty()
            || !provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err("dictation_harness_unsupported");
        }
        let settings = stored
            .get("model_providers")
            .and_then(|providers| providers.get(provider))
            .ok_or("dictation_harness_unsupported")?;
        command
            .arg("-c")
            .arg(format!("model_provider={}", json!(provider)));
        let settings = settings.as_table().ok_or("dictation_harness_unsupported")?;
        // Cabeçalhos e parâmetros não são repassados; sem eles o provedor recusaria calado.
        if ["query_params", "http_headers", "env_http_headers"]
            .iter()
            .any(|key| settings.contains_key(*key))
        {
            return Err("dictation_harness_unsupported");
        }
        for (key, value) in settings {
            // Credenciais literais permanecem em memória, nunca no argv.
            if key == "experimental_bearer_token" {
                let token = value.as_str().ok_or("dictation_harness_unsupported")?;
                environment.insert("HANGAR_DICTATION_PROVIDER_TOKEN".into(), token.into());
                command.arg("-c").arg(format!(
                    "model_providers.{provider}.env_key=\"HANGAR_DICTATION_PROVIDER_TOKEN\""
                ));
            } else if key == "env_key" {
                let name = value.as_str().ok_or("dictation_harness_unsupported")?;
                let secret = state
                    .accounts
                    .env
                    .base
                    .get(name)
                    .ok_or("dictation_organization_failed")?;
                environment.insert(name.into(), secret.clone());
                provider_config(
                    command,
                    &format!("model_providers.{provider}.{key}"),
                    value,
                )?;
            } else if matches!(
                key.as_str(),
                "name" | "base_url" | "wire_api" | "requires_openai_auth" | "auth"
            ) {
                provider_config(
                    command,
                    &format!("model_providers.{provider}.{key}"),
                    value,
                )?;
            }
        }
    }
    if stored.get("chatgpt_base_url").is_some() {
        return Err("dictation_harness_unsupported");
    }
    Ok(())
}

fn parse_output(bytes: &[u8], claude: bool) -> Result<String, &'static str> {
    if claude {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|_| "dictation_organization_failed")?;
        if value["is_error"].as_bool() == Some(true) {
            return Err("dictation_organization_failed");
        }
        return value["result"]
            .as_str()
            .map(str::to_owned)
            .ok_or("dictation_organization_failed");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "dictation_organization_failed")?;
    let mut output = None;
    let mut completed = false;
    for line in text.lines() {
        let value: Value =
            serde_json::from_str(line).map_err(|_| "dictation_organization_failed")?;
        if value["type"] == "turn.failed" {
            return Err("dictation_organization_failed");
        }
        if value["type"] == "turn.completed" {
            completed = true;
        }
        if value["type"] == "item.completed" {
            let item = &value["item"];
            match item["type"].as_str() {
                Some("agent_message") => output = item["text"].as_str().map(str::to_owned),
                Some("error") => {
                    if item["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("unrecognized configuration"))
                    {
                        return Err("dictation_cli_incompatible");
                    }
                }
                Some("command_execution" | "mcp_tool_call" | "web_search" | "image_generation") => {
                    return Err("dictation_cli_incompatible");
                }
                _ => {}
            }
        }
    }
    output
        .filter(|_| completed)
        .ok_or("dictation_organization_failed")
}

/// Arquivo só do dono do processo: leva prompt com a conversa ou a autenticação da conta.
fn private_file(path: &std::path::Path, contents: &str) -> Result<(), &'static str> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut file| file.write_all(contents.as_bytes()))
        .map_err(|_| "dictation_organization_failed")
}

fn provider_config(
    command: &mut tokio::process::Command,
    key: &str,
    value: &toml::Value,
) -> Result<(), &'static str> {
    if let Some(table) = value.as_table() {
        for (name, value) in table {
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err("dictation_harness_unsupported");
            }
            provider_config(command, &format!("{key}.{name}"), value)?;
        }
    } else {
        let value = serde_json::to_value(value).map_err(|_| "dictation_harness_unsupported")?;
        command.arg("-c").arg(format!("{key}={value}"));
    }
    Ok(())
}
