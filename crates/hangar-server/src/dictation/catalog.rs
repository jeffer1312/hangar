//! Catálogo real por conta; o formato público preserva capacidades de esforço e serviço.
use super::{context, process::Process};
use crate::accounts::catalog::AccountService;
use serde_json::{Value, json};
mod disk;
use disk::durable_count;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Cached {
    signature: Vec<Option<Vec<u8>>>,
    at: Instant,
    models: Vec<Value>,
    raw: Vec<Value>,
    version: String,
    /// Lista do próprio CLI do Claude: só muda com a versão dele ou a conta, que a assinatura já cobre.
    durable: bool,
}

#[derive(Default)]
pub struct Models {
    cache: Mutex<BTreeMap<(String, PathBuf), Cached>>,
    gates: Mutex<BTreeMap<(String, PathBuf), Arc<tokio::sync::Mutex<()>>>>,
    disk: std::sync::OnceLock<PathBuf>,
    writing: Mutex<()>,
    #[cfg(test)]
    codex_endpoint: Option<String>,
}

const CODEX_CATALOG_KEYS: [&str; 10] = [
    "model_catalog_json",
    "profile",
    "profiles",
    "model_provider",
    "model_providers",
    "cli_auth_credentials_store",
    "chatgpt_base_url",
    "forced_login_method",
    "forced_chatgpt_workspace_id",
    "features",
];

const SIGNED_FILES: [&str; 5] = ["auth.json", "config.toml", "settings.json", ".credentials.json", ".claude.json"];

/// Teto das listas do Claude guardadas sem prazo: a rota aceita qualquer pasta existente.
const DURABLE_LIMIT: usize = 32;

fn signed(sig: &[Option<Vec<u8>>], file: &str) -> Option<Option<Vec<u8>>> {
    SIGNED_FILES.iter().position(|signed| *signed == file).and_then(|slot| sig.get(slot).cloned())
}

/// A lista guardada serve ao token perto de vencer só se vier da mesma conta conhecida e do mesmo backend (a
/// última parte da assinatura do Claude); a versão do CLI e o resto do `settings.json` podem mudar.
fn same_source(saved: &[Option<Vec<u8>>], now: &[Option<Vec<u8>>]) -> bool {
    let unknown = Some(ring::digest::digest(&ring::digest::SHA256, b"null").as_ref().to_vec());
    let account = signed(now, ".claude.json").flatten();
    account.is_some() && account != unknown && signed(saved, ".claude.json").flatten() == account && saved.last() == now.last()
}

/// O backend que a conta usa: variáveis da conta e do `env` do `settings.json` que o escolhem, e o `apiKeyHelper`.
fn backend_digest(context: &context::Context) -> Option<Vec<u8>> {
    let chooses = |name: &str| name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE_CODE_USE_");
    let settings: Value = std::fs::read(context.home.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null);
    let settings_env: BTreeMap<&String, &Value> = settings["env"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| chooses(name))
        .collect();
    let env: BTreeMap<&String, &String> = context.env.iter().filter(|(name, _)| chooses(name)).collect();
    let source = json!({"env": env, "settings_env": settings_env, "api_key_helper": settings["apiKeyHelper"]});
    Some(ring::digest::digest(&ring::digest::SHA256, source.to_string().as_bytes()).as_ref().to_vec())
}

/// Identidade da conta, não o arquivo inteiro: a renovação de token reescreve `auth.json` e
/// `.credentials.json` durante a consulta e não pode passar por troca de conta.
fn signature(home: &Path) -> Vec<Option<Vec<u8>>> {
    SIGNED_FILES.iter()
    .map(|file| {
        let bytes = match std::fs::read(home.join(file)) {
            Ok(bytes) => bytes,
            // Ausente vale como vazio, como em `codex_configuration`.
            Err(error) if *file == "config.toml" && error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return None,
        };
        let identity = match *file {
            "auth.json" => serde_json::from_slice::<Value>(&bytes).ok().map(|mut value| {
                if let Some(tokens) = value.get_mut("tokens").and_then(Value::as_object_mut) {
                    for volatile in ["access_token", "refresh_token", "id_token"] {
                        tokens.remove(volatile);
                    }
                }
                if let Some(value) = value.as_object_mut() {
                    value.remove("last_refresh");
                }
                value.to_string().into_bytes()
            }),
            // O CLI regrava o login dos MCPs no mesmo arquivo; só o login do Claude é a conta.
            ".credentials.json" => serde_json::from_slice::<Value>(&bytes).ok().map(|value| {
                let mut oauth = value["claudeAiOauth"].clone();
                if let Some(oauth) = oauth.as_object_mut() {
                    for volatile in ["accessToken", "refreshToken", "expiresAt"] {
                        oauth.remove(volatile);
                    }
                }
                oauth.to_string().into_bytes()
            }),
            // O Codex reescreve plugins, projetos e avisos ao abrir; só conta, endpoint e Fast mudam o catálogo.
            "config.toml" => std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| toml::from_str::<toml::Table>(text).ok())
                .and_then(|table| {
                    let kept: Vec<_> = table
                        .iter()
                        .filter(|(key, _)| CODEX_CATALOG_KEYS.contains(&key.as_str()))
                        .collect();
                    serde_json::to_vec(&kept).ok()
                }),
            // Reescrito a todo momento pelo CLI; só a conta logada importa.
            // JSON inválido conta pelo arquivo inteiro: dois corrompidos não viram a mesma conta.
            ".claude.json" => serde_json::from_slice::<Value>(&bytes)
                .ok()
                .map(|value| value["oauthAccount"]["accountUuid"].to_string().into_bytes()),
            _ => None,
        }
        .unwrap_or(bytes);
        Some(
            ring::digest::digest(&ring::digest::SHA256, &identity)
                .as_ref()
                .to_vec(),
        )
    })
    .collect()
}

fn disk_path(service: &AccountService) -> PathBuf {
    crate::accounts::quotas::cache_path(
        &service.env.home,
        service.env.base.get("LOCALAPPDATA").map(String::as_str),
    )
    .with_file_name("model-catalog.json")
}

fn claude_cli_signature(service: &AccountService) -> Option<Vec<u8>> {
    let command = service.claude_command()?;
    let command = command.as_std();
    // O caminho real distingue versões do instalador; tamanho e data cobrem atualização no lugar.
    // No Windows, o comando pode ser Node + cli.js: os dois arquivos pertencem à identidade.
    let files = std::iter::once(command.get_program()).chain(command.get_args());
    let mut identity = Vec::new();
    for file in files {
        let path = Path::new(file).canonicalize().ok()?;
        let metadata = std::fs::metadata(&path).ok()?;
        identity.push((path, metadata.len(), metadata.modified().ok()?));
    }
    serde_json::to_vec(&identity).ok()
}

pub fn codex_overrides(command: &mut tokio::process::Command) {
    for (key, value) in codex_minimal_config() {
        command.arg("-c").arg(format!("{key}={value}"));
    }
}

/// O `codex exec` sem nada da conta além do login: sem shell, pesquisa, MCP, skills, plugins nem instruções.
pub fn codex_minimal_config() -> BTreeMap<String, Value> {
    serde_json::from_str(include_str!("../../../../resources/dictation-codex-config.json")).expect("configuração mínima válida")
}

pub fn codex_configuration(home: &Path) -> Result<toml::Value, &'static str> {
    let mut config = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(value) => {
            toml::from_str::<toml::Value>(&value).map_err(|_| "dictation_harness_unsupported")?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            toml::Value::Table(Default::default())
        }
        Err(_) => return Err("dictation_harness_unsupported"),
    };
    if let Some(profile) = config.get("profile").and_then(toml::Value::as_str) {
        let profile = config
            .get("profiles")
            .and_then(|p| p.get(profile))
            .and_then(toml::Value::as_table)
            .cloned()
            .ok_or("dictation_harness_unsupported")?;
        for key in [
            "model",
            "model_provider",
            "cli_auth_credentials_store",
            "chatgpt_base_url",
        ] {
            if let Some(value) = profile.get(key) {
                config
                    .as_table_mut()
                    .ok_or("dictation_harness_unsupported")?
                    .insert(key.into(), value.clone());
            }
        }
    }
    Ok(config)
}

pub fn codex_auth_override(
    command: &mut tokio::process::Command,
    service: &AccountService,
    context: &context::Context,
    config: &toml::Value,
) -> Result<(), &'static str> {
    let default = service
        .env
        .codex_default
        .canonicalize()
        .unwrap_or_else(|_| service.env.codex_default.clone());
    let store = if context.home != default {
        "file"
    } else {
        config
            .get("cli_auth_credentials_store")
            .and_then(toml::Value::as_str)
            .unwrap_or("auto")
    };
    if !matches!(store, "file" | "keyring" | "auto" | "ephemeral") {
        return Err("dictation_harness_unsupported");
    }
    command
        .arg("-c")
        .arg(format!("cli_auth_credentials_store={}", json!(store)));
    Ok(())
}

impl Models {
    pub fn invalidate(&self, home: Option<&Path>) {
        let mut cache = self.cache.lock().unwrap();
        let before = durable_count(&cache);
        if let Some(home) = home {
            let home = home.canonicalize().unwrap_or_else(|_| home.into());
            cache.retain(|(_, path), _| path != &home);
        } else {
            cache.clear();
        }
        if durable_count(&cache) != before {
            drop(cache);
            self.persist();
        }
    }
    /// O que o CLI do Claude devolveu na última consulta de alguma conta, sem abrir o CLI. Vazio = nenhuma ainda.
    pub fn last_claude(&self, service: &AccountService) -> Vec<Value> {
        self.load(service);
        let cache = self.cache.lock().unwrap();
        cache.values().filter(|row| row.durable).max_by_key(|row| row.at).map(|row| row.raw.clone()).unwrap_or_default()
    }
    pub async fn get(
        &self,
        service: &AccountService,
        slots: &tokio::sync::Semaphore,
        provider: &str,
        home: &Path,
        fresh: bool,
    ) -> Result<(Vec<Value>, Vec<Value>), &'static str> {
        let context = context::account(provider, home, &service.env)?;
        self.get_context(service, slots, &context, fresh).await
    }
    pub async fn get_context(
        &self,
        service: &AccountService,
        slots: &tokio::sync::Semaphore,
        context: &context::Context,
        fresh: bool,
    ) -> Result<(Vec<Value>, Vec<Value>), &'static str> {
        let key = crate::accounts::AccountKey::new(
            if context.provider == "claude" {
                crate::accounts::Provider::Claude
            } else {
                crate::accounts::Provider::Codex
            },
            &context.home,
        )
        .map_err(|_| "dictation_target_missing")?;
        let account_guard = Arc::new(
            service
                .locks
                .try_acquire(&key, crate::accounts::GuardMode::Shared)
                .map_err(|_| "dictation_account_busy")?,
        );
        let provider = context.provider.as_str();
        // A lista do motor e a do CLI da mesma conta não podem se sobrescrever.
        let key = (
            if context.engine.is_some() { format!("{provider}-engine") } else { provider.to_owned() },
            context.home.clone(),
        );
        let durable = provider == "claude" && context.engine.is_none();
        self.load(service);
        let mut sig = signature(&context.home);
        let account_signature = sig.clone();
        if durable {
            sig.push(claude_cli_signature(service));
            // A lista sem prazo segue o backend que a conta usa, não só os arquivos dela.
            sig.push(backend_digest(context));
        }
        if let Some(engine) = &context.engine {
            sig.push(Some(
                ring::digest::digest(&ring::digest::SHA256, engine.to_string().as_bytes())
                    .as_ref()
                    .to_vec(),
            ));
        }
        let gate = {
            let mut gates = self.gates.lock().unwrap();
            gates.retain(|_, gate| Arc::strong_count(gate) > 1);
            gates.entry(key.clone()).or_default().clone()
        };
        let _gate = gate.lock().await;
        let stored = self.cache.lock().unwrap().get(&key).cloned();
        let cached = stored.clone().filter(|row| row.signature == sig);
        if !fresh
            && let Some(row) = cached
                .as_ref()
                .filter(|row| row.durable || row.at.elapsed() < Duration::from_secs(600))
        {
            return Ok((row.models.clone(), row.raw.clone()));
        }
        // O CLI renova o token vencido ao subir, e o catálogo o encerra logo depois da resposta: encerrado no meio
        // da renovação, o token novo se perde e a conta desloga. A última lista da conta, mesmo de outra assinatura,
        // vale mais que arriscar o login, desde que seja da mesma conta. Sem nenhuma, o CLI abre como antes: quem usa o catálogo não pode ficar sem
        // ele, e o encerramento espera a trava da renovação. Conta com chave de API ou nuvem (Bedrock, Vertex,
        // Foundry) não depende do token.
        let api_auth = context.env.keys().any(|name| {
            matches!(name.as_str(), "ANTHROPIC_API_KEY" | "ANTHROPIC_AUTH_TOKEN") || name.starts_with("CLAUDE_CODE_USE_")
        }) || !context.settings["apiKeyHelper"].is_null();
        if durable
            && !api_auth
            && !crate::accounts::claude_refresh::token_clear_for_helper(&context.home, crate::state::monitor::wall_now())
            && let Some(row) = stored.filter(|row| {
                row.durable && same_source(&row.signature, &sig)
            })
        {
            tracing::info!(code = "model_catalog_kept_for_token", fresh, "catálogo de modelos: token perto de vencer, devolvida a última lista da conta");
            return Ok((row.models, row.raw));
        }
        // Só a consulta real ocupa vaga; o cache continua respondendo com as vagas cheias.
        let _slot = slots.try_acquire().map_err(|_| "dictation_busy")?;
        let (models, raw, version) = if provider == "claude" {
            let raw = if context.engine.is_some() {
                engine_models(context).await?
            } else {
                claude(service, context, account_guard.clone()).await?
            };
            (
                parse("claude", &json!({"models":raw}), None)
                    .map_err(|_| "dictation_catalog_unavailable")?,
                raw,
                String::new(),
            )
        } else {
            #[cfg(not(test))]
            let version = version(service, context, account_guard.clone()).await?;
            #[cfg(test)]
            let version = if self.codex_endpoint.is_some() {
                "0.162.1".into()
            } else {
                version(service, context, account_guard.clone()).await?
            };
            match codex_http(
                &context.home,
                &version,
                #[cfg(test)]
                self.codex_endpoint.as_deref(),
            )
            .await
            {
                Ok(Some(raw)) => {
                    let data = codex_http_models(&raw);
                    (
                        parse("codex", &json!({"data":data}), None)
                            .map_err(|_| "dictation_catalog_unavailable")?,
                        raw,
                        version,
                    )
                }
                Err("dictation_catalog_rate_limited") => {
                    if cached.is_some() {
                        let mut cache = self.cache.lock().unwrap();
                        if let Some(row) = cache.get_mut(&key).filter(|row| row.signature == sig) {
                            row.at = Instant::now();
                            return Ok((row.models.clone(), row.raw.clone()));
                        }
                    }
                    return Err("dictation_catalog_rate_limited");
                }
                other => {
                    let data = match codex(service, context, account_guard.clone()).await {
                        Ok(data) => data,
                        Err(code) => {
                            if let Err(http) = other {
                                tracing::warn!(
                                    code,
                                    http,
                                    "catálogo do ditado: o HTTP falhou antes e o app-server também"
                                );
                            }
                            return Err(code);
                        }
                    };
                    (
                        parse("codex", &data, None).map_err(|_| "dictation_catalog_unavailable")?,
                        Vec::new(),
                        version,
                    )
                }
            }
        };
        let models = if provider == "codex" && !fast_enabled(&context.home) {
            models
                .into_iter()
                .map(|mut model| {
                    if let Some(services) = model["service_tiers"].as_array_mut() {
                        services.retain(|s| s["id"] != "priority" && s["id"] != "ultrafast");
                    }
                    model
                })
                .collect()
        } else {
            models
        };
        if signature(&context.home) != account_signature {
            return Err("dictation_target_changed");
        }
        let mut cache = self.cache.lock().unwrap();
        // Listas do Claude e as demais têm tetos separados: a proteção do login de uma conta não depende de
        // consultas de Codex ou de motor.
        let full = if durable { durable_count(&cache) >= DURABLE_LIMIT } else { cache.len() - durable_count(&cache) >= 64 };
        if full && !cache.contains_key(&key) {
            let oldest = cache
                .iter()
                .filter(|(_, value)| value.durable == durable)
                .min_by_key(|(_, value)| value.at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                cache.remove(&oldest);
            }
        }
        cache.insert(
            key,
            Cached {
                signature: sig,
                at: Instant::now(),
                models: models.clone(),
                raw: raw.clone(),
                version,
                durable,
            },
        );
        if durable {
            drop(cache);
            self.persist();
        }
        Ok((models, raw))
    }
    pub async fn raw_model(
        &self,
        service: &AccountService,
        home: &Path,
        config: &Value,
        slug: &str,
        version: &str,
    ) -> Result<Value, &'static str> {
        let raw = if let Some(path) = config["model_catalog_json"].as_str() {
            let path = Path::new(path);
            if !path.is_absolute() {
                return Err("session_transfer_model_capacity_unknown");
            }
            let value: Value = serde_json::from_slice(
                &std::fs::read(path).map_err(|_| "session_transfer_model_capacity_unknown")?,
            )
            .map_err(|_| "session_transfer_model_capacity_unknown")?;
            value["models"]
                .as_array()
                .cloned()
                .ok_or("session_transfer_model_capacity_unknown")?
        } else {
            if config["model_provider"]
                .as_str()
                .is_some_and(|p| p != "openai")
                || !config["chatgpt_base_url"].is_null()
                || !config["model_providers"]["openai"].is_null()
            {
                return Err("session_transfer_model_capacity_unknown");
            }
            let home = home
                .canonicalize()
                .map_err(|_| "session_transfer_model_capacity_unknown")?;
            let sig = signature(&home);
            let cached = self
                .cache
                .lock()
                .unwrap()
                .get(&("codex".into(), home.clone()))
                .filter(|row| {
                    row.signature == sig
                        && row.version == version
                        && row.at.elapsed() < Duration::from_secs(600)
                        && !row.raw.is_empty()
                })
                .cloned();
            if let Some(row) = cached {
                row.raw
            } else {
                codex_http(
                    &home,
                    version,
                    #[cfg(test)]
                    self.codex_endpoint.as_deref(),
                )
                .await
                .map_err(|code| {
                    if code == HTTP_FAILED {
                        "session_transfer_model_capacity_unknown"
                    } else {
                        code
                    }
                })?
                .ok_or("session_transfer_model_capacity_unknown")?
            }
        };
        let mut selected = raw.into_iter().filter(|m| m["slug"].as_str() == Some(slug));
        let model = selected
            .next()
            .ok_or("session_transfer_model_capacity_unknown")?;
        if selected.next().is_some()
            || model["used_fallback_model_metadata"].as_bool() == Some(true)
        {
            return Err("session_transfer_model_capacity_unknown");
        }
        let _ = service;
        Ok(model)
    }
}

async fn engine_models(context: &context::Context) -> Result<Vec<Value>, &'static str> {
    let url = context
        .env
        .get("ANTHROPIC_BASE_URL")
        .ok_or("dictation_catalog_unavailable")?
        .trim_end_matches('/');
    let endpoint = if url.ends_with("/v1") {
        format!("{url}/models")
    } else {
        format!("{url}/v1/models")
    };
    let key = context
        .env
        .get("ANTHROPIC_API_KEY")
        .ok_or("dictation_catalog_unavailable")?;
    let client = crate::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "dictation_catalog_unavailable")?;
    let response = client
        .get(endpoint)
        .bearer_auth(key)
        .header("x-api-key", key)
        .send()
        .await
        .map_err(|_| "dictation_catalog_unavailable")?;
    if !response.status().is_success() {
        return Err("dictation_catalog_unavailable");
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "dictation_catalog_unavailable")?;
    if bytes.len() > 1024 * 1024 {
        return Err("dictation_catalog_unavailable");
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "dictation_catalog_unavailable")?;
    let prefix = context
        .engine
        .as_ref()
        .and_then(|e| e["dictation_prefix"].as_str())
        .map(|p| format!("{p}/"));
    let models=value["data"].as_array().ok_or("dictation_catalog_unavailable")?.iter().filter_map(|m|m["id"].as_str()
        .filter(|id|prefix.as_ref().is_none_or(|prefix|id.starts_with(prefix)))
        .map(|id|json!({"value":id,"displayName":m["name"].as_str().unwrap_or(id),"description":m["description"]}))).collect::<Vec<_>>();
    if models.is_empty() {
        Err("dictation_catalog_unavailable")
    } else {
        Ok(models)
    }
}

async fn version(
    service: &AccountService,
    context: &context::Context,
    guard: Arc<crate::accounts::AccountGuard>,
) -> Result<String, &'static str> {
    let mut command = service.codex_command().ok_or("dictation_cli_missing")?;
    command.arg("--version").env_clear().envs(&context.env);
    let output = super::process::limited_output_guarded(
        command,
        tempfile::tempdir().map_err(|_| "dictation_catalog_unavailable")?,
        "",
        Duration::from_secs(10),
        Some(guard),
    )
    .await
    .map_err(|code| {
        if code == "dictation_organization_timeout" {
            "dictation_catalog_timeout"
        } else {
            code
        }
    })?;
    let text = std::str::from_utf8(&output).map_err(|_| "dictation_catalog_unavailable")?;
    crate::codex_tui::update::cli_version(text).ok_or("dictation_catalog_unavailable")
}

async fn claude(
    service: &AccountService,
    context: &context::Context,
    guard: Arc<crate::accounts::AccountGuard>,
) -> Result<Vec<Value>, &'static str> {
    let mut command = service.claude_command().ok_or("dictation_cli_missing")?;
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
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .env_clear()
        .envs(&context.env);
    let directory = tempfile::tempdir().map_err(|_| "dictation_catalog_unavailable")?;
    if !context.settings.as_object().is_none_or(|s| s.is_empty()) {
        let file = directory.path().join("auth-settings.json");
        std::fs::write(&file, context.settings.to_string())
            .map_err(|_| "dictation_catalog_unavailable")?;
        command.arg("--settings").arg(file);
    }
    let mut process = Process::open(command, directory)?;
    process.protect_account(guard);
    let outcome=tokio::time::timeout(Duration::from_secs(30),async{
        process.write(&format!("{}\n",json!({"type":"control_request","request_id":"catalog-init","request":{"subtype":"initialize"}}))).await?;
        process.response(&json!("catalog-init"),true).await?;
        process.write(&format!("{}\n",json!({"type":"control_request","request_id":"catalog-models","request":{"subtype":"list_models"}}))).await?;
        let data=process.response(&json!("catalog-models"),true).await?;
        data["models"].as_array().cloned().filter(|rows|!rows.is_empty()).ok_or("dictation_catalog_unavailable")
    }).await.unwrap_or(Err("dictation_catalog_timeout"));
    process.stop().await;
    outcome
}

async fn codex(
    service: &AccountService,
    context: &context::Context,
    guard: Arc<crate::accounts::AccountGuard>,
) -> Result<Value, &'static str> {
    let mut command = service.codex_command().ok_or("dictation_cli_missing")?;
    codex_overrides(&mut command);
    codex_auth_override(
        &mut command,
        service,
        context,
        &codex_configuration(&context.home)?,
    )?;
    command.arg("app-server").env_clear().envs(&context.env);
    let mut process = Process::open(
        command,
        tempfile::tempdir().map_err(|_| "dictation_catalog_unavailable")?,
    )?;
    process.protect_account(guard);
    let outcome=tokio::time::timeout(Duration::from_secs(30),async{
        process.write(&format!("{}\n",json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"hangar_dictation","version":env!("CARGO_PKG_VERSION")}}}))).await?;
        process.response(&json!(1),false).await?;
        process.write(&format!("{}\n",json!({"method":"initialized"}))).await?;
        let mut rows=Vec::new();let mut cursor=Value::Null;
        for page in 0..32 {
            let id=page+2;
            process.write(&format!("{}\n",json!({"id":id,"method":"model/list","params":{"cursor":cursor,"limit":100,"includeHidden":false}}))).await?;
            let data=process.response(&json!(id),false).await?;
            rows.extend(data["data"].as_array().cloned().ok_or("dictation_catalog_unavailable")?);
            cursor=data["nextCursor"].clone();if cursor.is_null(){return Ok(json!({"data":rows}));}
        }
        Err("dictation_catalog_unavailable")
    }).await.unwrap_or(Err("dictation_catalog_timeout"));
    process.stop().await;
    outcome
}

fn fast_enabled(home: &Path) -> bool {
    let value = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    let Ok(config) = toml::from_str::<toml::Value>(&value) else {
        return false;
    };
    let mut enabled = config
        .get("features")
        .and_then(|f| f.get("fast_mode"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    if let Some(profile) = config.get("profile").and_then(toml::Value::as_str) {
        let Some(profile) = config.get("profiles").and_then(|p| p.get(profile)) else {
            return false;
        };
        enabled = profile
            .get("features")
            .and_then(|f| f.get("fast_mode"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(enabled);
    }
    enabled
}

async fn codex_http(
    home: &Path,
    version: &str,
    #[cfg(test)] endpoint_override: Option<&str>,
) -> Result<Option<Vec<Value>>, &'static str> {
    use base64::Engine;
    let config = codex_configuration(home)?;
    if config
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .is_some_and(|p| p != "openai")
        || config.get("chatgpt_base_url").is_some()
    {
        return Ok(None);
    }
    let raw = match std::fs::read(home.join("auth.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    {
        Some(raw) => raw,
        None => return Ok(None),
    };
    let Some(token) = raw["tokens"]["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let Some(account) = raw["tokens"]["account_id"]
        .as_str()
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let payload = token
        .split('.')
        .nth(1)
        .and_then(|s| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(s.trim_end_matches('='))
                .ok()
        })
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.);
    if payload
        .and_then(|p| p["exp"].as_f64())
        .is_none_or(|exp| exp - now <= 60.)
    {
        return Ok(None);
    }
    let client = crate::http_client()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "dictation_catalog_unavailable")?;
    let endpoint = format!(
        "https://chatgpt.com/backend-api/codex/models?client_version={}",
        form_urlencoded::byte_serialize(version.as_bytes()).collect::<String>()
    );
    #[cfg(test)]
    let endpoint = endpoint_override.unwrap_or(&endpoint);
    let response = match client
        .get(endpoint)
        .bearer_auth(token)
        .header("chatgpt-account-id", account)
        .header("user-agent", "codex-cli")
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            let cause = if error.is_timeout() {
                "timeout"
            } else if error.is_connect() {
                "connect"
            } else {
                "transport"
            };
            return Err(http_failed(cause, None));
        }
    };
    let status = response.status().as_u16();
    if status == 429 {
        return Err("dictation_catalog_rate_limited");
    }
    if !response.status().is_success() {
        return Err(http_failed("status", Some(status)));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| http_failed("body", Some(status)))?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(http_failed("too_large", Some(status)));
    }
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|v| v["models"].as_array().cloned())
        .map(Some)
        .ok_or_else(|| http_failed("invalid_response", Some(status)))
}

/// Código interno: quem chama cai no app-server, então a causa fica no diário.
const HTTP_FAILED: &str = "dictation_catalog_http_failed";
fn http_failed(cause: &str, status: Option<u16>) -> &'static str {
    tracing::warn!(
        code = HTTP_FAILED,
        cause,
        status,
        "catálogo HTTP do Codex falhou"
    );
    HTTP_FAILED
}

/// Modelo sem `supported_reasoning_levels` entra sem nível de esforço selecionável.
fn codex_http_models(raw: &[Value]) -> Vec<Value> {
    let mut raw = raw.to_vec();
    raw.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    raw.into_iter().filter(|m|m.is_object()).map(|m| {
        let levels = m["supported_reasoning_levels"].as_array().map(Vec::as_slice).unwrap_or_else(|| {
            tracing::warn!(model = %m["slug"], "catálogo HTTP do Codex sem supported_reasoning_levels");
            &[]
        });
        json!({"model":m["slug"],"displayName":m["display_name"],"description":m["description"],"hidden":m["visibility"]!="list",
            "supportedReasoningEfforts":levels.iter().map(|level|json!({"reasoningEffort":level["effort"]})).collect::<Vec<_>>(),
            "defaultReasoningEffort":m["default_reasoning_level"],"serviceTiers":m["service_tiers"],"defaultServiceTier":m["default_service_tier"],"additionalSpeedTiers":m["additional_speed_tiers"]})
    }).collect()
}

pub fn parse(
    provider: &str,
    catalog: &Value,
    current: Option<&str>,
) -> Result<Vec<Value>, &'static str> {
    let rows = catalog
        .get(if provider == "claude" {
            "models"
        } else {
            "data"
        })
        .and_then(Value::as_array)
        .ok_or("Catálogo de modelos inválido.")?;
    // Nenhuma linha com níveis é CLI ou motor que não os informa; havendo alguma, a linha sem eles é modelo sem esforço.
    let has_levels = provider == "claude" && rows.iter().any(|row| row["supportedEffortLevels"].is_array());
    let mut out = Vec::new();
    for model in rows {
        let Some(id) = model
            .get(if provider == "claude" {
                "value"
            } else {
                "model"
            })
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if model["hidden"].as_bool() == Some(true) {
            continue;
        }
        let name = model["displayName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let description = model["description"].as_str().unwrap_or("");
        if provider == "claude" {
            let active = current
                .map(|current| current == id || model["resolvedModel"].as_str() == Some(current))
                .unwrap_or(id == "default");
            let mut row = json!({"id":id,"name":name,"desc":description,"active":active});
            if has_levels {
                row["efforts"] = model["supportedEffortLevels"].as_array().into_iter().flatten()
                    .filter(|level| level.as_str().is_some_and(|level| crate::runtime::claude_launch::EFFORTS.contains(&level)))
                    .cloned().collect();
            }
            out.push(row);
        } else {
            let list = |key: &str| -> Result<Vec<Value>, &'static str> {
                match model.get(key) {
                    None | Some(Value::Null) => Ok(Vec::new()),
                    Some(Value::Array(rows)) => Ok(rows.clone()),
                    _ => Err("Capacidades de modelo inválidas."),
                }
            };
            let efforts: Vec<_> = list("supportedReasoningEfforts")?
                .iter()
                .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                .collect();
            let services: Vec<_> = list("serviceTiers")?
                .into_iter()
                .filter(|s| {
                    s["id"].as_str().is_some_and(|id| !id.is_empty())
                        && s["hidden"].as_bool() != Some(true)
                })
                .collect();
            out.push(json!({"id":id,"name":name,"desc":description,"efforts":efforts,
                "default_effort":model["defaultReasoningEffort"],"service_tiers":services,
                "default_service_tier":model["defaultServiceTier"],"additional_speed_tiers":list("additionalSpeedTiers")?}));
        }
    }
    if out.is_empty() {
        Err("O catálogo não devolveu nenhum modelo disponível.")
    } else {
        Ok(out)
    }
}

pub fn validate(
    models: &[Value],
    model: Option<&str>,
    effort: Option<&str>,
    tier: Option<&str>,
) -> Result<(), String> {
    if tier.is_some_and(|t| !crate::session_open::ServiceTier::NAMES.contains(&t)) {
        return Err("service_tier: use default, priority ou ultrafast".into());
    }
    let fast = tier.filter(|t| *t != "default");
    let Some(model) = model else {
        return match fast {
            Some(tier) => Err(format!("service_tier {tier} exige modelo explícito do catálogo do Codex")),
            None => Ok(()),
        };
    };
    let row = models
        .iter()
        .find(|row| row["id"].as_str() == Some(model))
        .ok_or_else(|| format!("Modelo fora do catálogo: {model}"))?;
    if let Some(effort) = effort
        && !row["efforts"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|e| e.as_str() == Some(effort)))
    {
        return Err(format!("Nível fora do suporte de {model}: {effort}"));
    }
    // O Ultra Fast só aparece no catálogo das contas que o têm (Pro e Pro Max).
    if let Some(tier) = fast
        && !row["service_tiers"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|s| s["id"] == tier))
    {
        return Err(format!("service_tier {tier} indisponível para {model}"));
    }
    Ok(())
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    async fn endpoint(
        status: u16,
        body: Value,
    ) -> (
        String,
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (seen, received) = tokio::sync::oneshot::channel();
        let (release, wait) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            loop {
                let mut line = String::new();
                assert!(stream.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            seen.send(()).unwrap();
            let _ = wait.await;
            let body = body.to_string();
            stream.get_mut().write_all(format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        });
        (format!("http://{address}/models"), received, release)
    }

    fn account(
        service: &AccountService,
        root: &Path,
        name: &str,
        provider: &str,
    ) -> context::Context {
        let home = root.join(name);
        std::fs::create_dir_all(&home).unwrap();
        context::account(provider, &home, &service.env).unwrap()
    }

    fn service(root: &Path) -> AccountService {
        AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), root.to_string_lossy().into_owned())].into(),
        ))
    }

    #[tokio::test]
    async fn cached_account_remains_available_while_another_account_catalog_is_pending() {
        let root = tempfile::tempdir().unwrap();
        let service = Arc::new(service(root.path()));
        let models = Arc::new(Models::default());
        let mut first = account(&service, root.path(), "first", "claude");
        let mut second = account(&service, root.path(), "second", "claude");
        let (second_url, second_seen, second_release) =
            endpoint(200, json!({"data":[{"id":"model-second"}]})).await;
        second.env.insert("ANTHROPIC_BASE_URL".into(), second_url);
        second
            .env
            .insert("ANTHROPIC_API_KEY".into(), "fixture-key".into());
        second.engine = Some(json!({"name":"fixture"}));
        second_release.send(()).unwrap();
        assert_eq!(
            models
                .get_context(&service, &tokio::sync::Semaphore::new(4), &second, false)
                .await
                .unwrap()
                .0[0]["id"],
            "model-second"
        );
        second_seen.await.unwrap();
        let (first_url, first_seen, first_release) =
            endpoint(200, json!({"data":[{"id":"model-first"}]})).await;
        first.env.insert("ANTHROPIC_BASE_URL".into(), first_url);
        first
            .env
            .insert("ANTHROPIC_API_KEY".into(), "fixture-key".into());
        first.engine = Some(json!({"name":"fixture"}));
        let pending = tokio::spawn({
            let models = models.clone();
            let service = service.clone();
            async move { models.get_context(&service, &tokio::sync::Semaphore::new(4), &first, false).await }
        });
        first_seen.await.unwrap();
        let cached = tokio::time::timeout(
            Duration::from_secs(1),
            models.get_context(&service, &tokio::sync::Semaphore::new(4), &second, false),
        )
        .await;
        first_release.send(()).unwrap();
        pending.await.unwrap().unwrap();
        assert_eq!(
            cached
                .expect("uma conta pendente não pode bloquear o catálogo em cache de outra conta")
                .unwrap()
                .0[0]["id"],
            "model-second"
        );
    }

    #[tokio::test]
    async fn invalidation_during_rate_limited_request_does_not_poison_the_catalog() {
        use base64::Engine;
        let root = tempfile::tempdir().unwrap();
        let service = Arc::new(service(root.path()));
        let context = account(&service, root.path(), "codex", "codex");
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"exp":4102444800}"#);
        std::fs::write(context.home.join("auth.json"), json!({"tokens":{"access_token":format!("fixture.{payload}.signature"),"account_id":"fixture-account"}}).to_string()).unwrap();
        let (url, seen, release) = endpoint(429, json!({})).await;
        let models = Arc::new(Models {
            codex_endpoint: Some(url),
            ..Models::default()
        });
        let key = ("codex".into(), context.home.clone());
        models.cache.lock().unwrap().insert(
            key.clone(),
            Cached {
                signature: signature(&context.home),
                at: Instant::now() - Duration::from_secs(601),
                models: vec![json!({"id":"old-model"})],
                raw: vec![],
                version: "0.162.1".into(),
                durable: false,
            },
        );
        let pending = tokio::spawn({
            let models = models.clone();
            let service = service.clone();
            let context = context.clone();
            async move { models.get_context(&service, &tokio::sync::Semaphore::new(4), &context, false).await }
        });
        seen.await.unwrap();
        models.invalidate(Some(&context.home));
        release.send(()).unwrap();
        assert_eq!(
            pending
                .await
                .expect("uma invalidação concorrente não pode causar pânico"),
            Err("dictation_catalog_rate_limited")
        );
        models.cache.lock().unwrap().insert(
            key,
            Cached {
                signature: signature(&context.home),
                at: Instant::now(),
                models: vec![json!({"id":"new-model"})],
                raw: vec![],
                version: "0.162.1".into(),
                durable: false,
            },
        );
        assert_eq!(
            models
                .get_context(&service, &tokio::sync::Semaphore::new(4), &context, false)
                .await
                .unwrap()
                .0[0]["id"],
            "new-model"
        );
    }

    #[test]
    fn the_last_claude_catalog_is_still_the_last_after_each_restart() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        // Da consulta mais antiga para a mais nova, ao contrário da ordem alfabética das contas.
        let row = |home: &str| json!({"home": root.path().join(home), "signature": [], "models": [], "raw": [{"value": home}]});
        let path = disk_path(&service);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, json!([row("z"), row("a")]).to_string()).unwrap();
        let first = Models::default();
        assert_eq!(first.last_claude(&service)[0]["value"], "a");
        first.persist();
        assert_eq!(Models::default().last_claude(&service)[0]["value"], "a");
    }

    async fn codex_catalog_while_config_changes(before: Option<&str>, after: &str) -> Result<Vec<Value>, &'static str> {
        use base64::Engine;
        let root = tempfile::tempdir().unwrap();
        let service = Arc::new(service(root.path()));
        let context = account(&service, root.path(), "codex", "codex");
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"exp":4102444800}"#);
        std::fs::write(context.home.join("auth.json"), json!({"tokens":{"access_token":format!("fixture.{payload}.signature"),"account_id":"fixture-account"}}).to_string()).unwrap();
        if let Some(before) = before {
            std::fs::write(context.home.join("config.toml"), before).unwrap();
        }
        let (url, seen, release) = endpoint(200, json!({"models":[{"slug":"gpt-fixture","display_name":"Fixture","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]}]})).await;
        let models = Arc::new(Models { codex_endpoint: Some(url), ..Models::default() });
        let pending = tokio::spawn({
            let (models, service, context) = (models.clone(), service.clone(), context.clone());
            async move { models.get_context(&service, &tokio::sync::Semaphore::new(4), &context, false).await }
        });
        seen.await.unwrap();
        std::fs::write(context.home.join("config.toml"), after).unwrap();
        release.send(()).unwrap();
        pending.await.unwrap().map(|(models, _)| models)
    }

    #[tokio::test]
    async fn codex_bookkeeping_in_config_during_the_request_keeps_the_catalog() {
        let models = codex_catalog_while_config_changes(
            Some("model = \"gpt-fixture\"\n[marketplaces.m]\nlast_updated = \"2026-10-13T10:00:00Z\"\n"),
            "model = \"gpt-fixture\"\n[marketplaces.m]\nlast_updated = \"2026-10-14T15:03:50Z\"\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n[notice]\nhide_full_access_warning = true\n",
        )
        .await
        .expect("o Codex reescreve marketplaces, projects e notice ao abrir; isso não é troca de conta");
        assert_eq!(models[0]["id"], "gpt-fixture");
    }

    #[tokio::test]
    async fn codex_config_created_during_the_request_keeps_the_catalog() {
        let models = codex_catalog_while_config_changes(None, "[projects.\"/w\"]\ntrust_level = \"trusted\"\n")
            .await
            .expect("config.toml ausente vale como vazio, como em codex_configuration");
        assert_eq!(models[0]["id"], "gpt-fixture");
    }

    #[tokio::test]
    async fn codex_profile_change_during_the_request_still_refuses_the_catalog() {
        assert_eq!(
            codex_catalog_while_config_changes(Some("profile = \"a\"\n[profiles.a]\n[profiles.b]\n"), "profile = \"b\"\n[profiles.a]\n[profiles.b]\n").await,
            Err("dictation_target_changed")
        );
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    #[test]
    fn parse_keeps_model_identity_and_capabilities_and_hides_unavailable_models() {
        let models = parse("codex", &json!({"data":[
            {"model":"modelo-real","displayName":"Nome visível","description":"Descrição",
             "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],
             "defaultReasoningEffort":"low","serviceTiers":[{"id":"priority"},{"id":"oculto","hidden":true}],
             "additionalSpeedTiers":[]},
            {"model":"não-oferecer","hidden":true}]}), None).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["id"], "modelo-real");
        assert_eq!(models[0]["name"], "Nome visível");
        assert_eq!(models[0]["efforts"], json!(["low", "high"]));
        assert_eq!(models[0]["service_tiers"], json!([{"id":"priority"}]));
    }

    #[test]
    fn parse_claude_keeps_the_levels_of_each_model_only_when_the_cli_reports_them() {
        let models = parse("claude", &json!({"models":[
            {"value":"opus","supportedEffortLevels":["low","max","level-the-server-refuses"]},{"value":"old"}]}), None).unwrap();
        assert_eq!(models[0]["efforts"], json!(["low", "max"]));
        assert_eq!(models[1]["efforts"], json!([]));
        let silent = parse("claude", &json!({"models":[{"value":"opus"}]}), None).unwrap();
        assert!(silent[0].get("efforts").is_none());
    }

    #[test]
    fn empty_catalog_is_refused_without_inventing_model_aliases() {
        assert!(parse("codex", &json!({"data":[]}), None).is_err());
        assert!(parse("claude", &json!({"models":[]}), Some("default")).is_err());
        assert!(parse("codex", &json!({"data":[{"model":"só-oculto","hidden":true}]}), None).is_err());
        assert!(parse("codex", &json!({}), None).is_err(), "sem a lista não há catálogo");
    }

    #[test]
    fn effort_and_service_tier_are_validated_against_the_chosen_model() {
        let models = [json!({"id":"modelo-real","efforts":["low"],"service_tiers":[]})];
        assert!(validate(&models, Some("modelo-real"), Some("high"), None).is_err());
        assert!(validate(&models, Some("modelo-real"), None, Some("priority")).is_err());
        assert!(validate(&models, Some("fora"), Some("low"), None).is_err());
        assert!(validate(&models, Some("modelo-real"), Some("low"), None).is_ok());
        assert!(validate(&models, None, None, Some("priority")).is_err(), "priority exige modelo explícito");
        let pro = [json!({"id":"m","efforts":[],"service_tiers":[{"id":"priority"},{"id":"ultrafast"}]})];
        let plus = [json!({"id":"m","efforts":[],"service_tiers":[{"id":"priority"}]})];
        assert!(validate(&pro, Some("m"), None, Some("ultrafast")).is_ok());
        assert!(validate(&plus, Some("m"), None, Some("ultrafast")).is_err(), "Ultra Fast só onde o catálogo da conta o lista");
        assert!(validate(&plus, Some("m"), None, Some("flex")).is_err());
    }
}

#[cfg(test)]
mod token_tests {
    use super::*;

    const EXPIRED_MS: u64 = 1_000;
    const FAR_MS: u64 = 4_102_444_800_000;

    fn service(root: &Path) -> AccountService {
        AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), root.to_string_lossy().into_owned())].into(),
        ))
    }

    fn claude_account(service: &AccountService, root: &Path, expires_ms: u64) -> context::Context {
        let home = root.join("conta");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":expires_ms}}).to_string(),
        )
        .unwrap();
        std::fs::write(home.join(".claude.json"), json!({"oauthAccount":{"accountUuid":"conta"}}).to_string()).unwrap();
        context::account("claude", &home, &service.env).unwrap()
    }

    /// Lista gravada por uma subida anterior do servidor.
    fn saved(service: &AccountService, context: &context::Context, id: &str) {
        let mut sig = signature(&context.home);
        sig.push(claude_cli_signature(service));
        sig.push(backend_digest(context));
        let path = disk_path(service);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let rows = json!([{"home": context.home, "signature": sig, "models": [{"id": id}], "raw": [{"value": id}]}]);
        std::fs::write(path, rows.to_string()).unwrap();
    }

    // Sem PATH no ambiente da conta o CLI não existe: abrir o Claude dá `dictation_cli_missing`. No macOS o
    // login fica no chaveiro e o arquivo não decide.
    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn expired_token_keeps_the_last_list_without_opening_the_cli() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), EXPIRED_MS);
        saved(&service, &context, "anterior");
        let fresh = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(fresh.unwrap().0[0]["id"], "anterior");
    }

    #[tokio::test]
    async fn expired_token_without_a_list_still_asks_the_cli() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), EXPIRED_MS);
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, false).await;
        assert_eq!(answer, Err("dictation_cli_missing"));
    }

    #[tokio::test]
    async fn expired_token_does_not_serve_the_list_of_another_account() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), EXPIRED_MS);
        std::fs::write(context.home.join(".claude.json"), json!({"oauthAccount":{"accountUuid":"anterior"}}).to_string()).unwrap();
        saved(&service, &context, "anterior");
        std::fs::write(context.home.join(".claude.json"), json!({"oauthAccount":{"accountUuid":"nova"}}).to_string()).unwrap();
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(answer, Err("dictation_cli_missing"));
    }

    #[tokio::test]
    async fn expired_token_without_a_known_account_still_asks_the_cli() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), EXPIRED_MS);
        std::fs::write(context.home.join(".claude.json"), "{}").unwrap();
        saved(&service, &context, "anterior");
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(answer, Err("dictation_cli_missing"));
    }

    #[tokio::test]
    async fn expired_token_does_not_serve_the_list_of_another_backend() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), EXPIRED_MS);
        saved(&service, &context, "anterior");
        std::fs::write(context.home.join("settings.json"), json!({"env":{"ANTHROPIC_BASE_URL":"http://proxy"}}).to_string()).unwrap();
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(answer, Err("dictation_cli_missing"));
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn expired_token_keeps_the_list_when_settings_change_without_touching_the_backend() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), EXPIRED_MS);
        saved(&service, &context, "anterior");
        std::fs::write(context.home.join("settings.json"), json!({"permissions":{"allow":["Bash(ls)"]}}).to_string()).unwrap();
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(answer.unwrap().0[0]["id"], "anterior");
    }

    #[tokio::test]
    async fn api_key_account_with_a_cleared_login_still_asks_the_cli() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let mut context = claude_account(&service, root.path(), EXPIRED_MS);
        saved(&service, &context, "anterior");
        context.env.insert("ANTHROPIC_API_KEY".into(), "fixture-key".into());
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(answer, Err("dictation_cli_missing"));
    }

    #[tokio::test]
    async fn cloud_backend_account_with_a_cleared_login_still_asks_the_cli() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let mut context = claude_account(&service, root.path(), EXPIRED_MS);
        context.env.insert("CLAUDE_CODE_USE_BEDROCK".into(), "1".into());
        saved(&service, &context, "anterior");
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, true).await;
        assert_eq!(answer, Err("dictation_cli_missing"));
    }

    #[tokio::test]
    async fn saved_list_survives_a_server_restart() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let context = claude_account(&service, root.path(), FAR_MS);
        saved(&service, &context, "gravado");
        let before = Models::default();
        before.load(&service);
        std::fs::remove_file(disk_path(&service)).unwrap();
        before.persist();
        let answer = Models::default().get_context(&service, &tokio::sync::Semaphore::new(4), &context, false).await;
        assert_eq!(answer.unwrap().1, vec![json!({"value":"gravado"})]);
    }

    #[test]
    fn mcp_login_rewrite_keeps_the_account_signature() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let write = |extra: Value| {
            let mut value = json!({"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":FAR_MS,"accountUuid":"u"}});
            value["mcpOAuth"] = extra;
            std::fs::write(home.join(".credentials.json"), value.to_string()).unwrap();
            signature(home)
        };
        assert_eq!(write(json!({"x":{"tokenlessRejectedAt":1}})), write(json!({"x":{"tokenlessRejectedAt":2}})));
    }
}
