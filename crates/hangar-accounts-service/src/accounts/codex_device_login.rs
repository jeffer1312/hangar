//! Cofre, Codex e destinos Pi/omp são gravados aqui, sem largar a guarda da conta antes do fim do I/O.
use super::{
    AccountGuard, AccountKey, GuardMode, Provider,
    catalog::{Account, AccountError, AccountService},
    codex_login::CodexInvalidator,
    runtime::AccountRuntime,
    storage,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

#[derive(Default)]
struct Attempts {
    closing: bool,
    active: Vec<watch::Sender<bool>>,
}
#[derive(Clone, Default)]
pub struct DeviceLogins {
    state: Arc<Mutex<Attempts>>,
}
impl DeviceLogins {
    pub async fn close(&self) {
        let active = {
            let mut state = self.state.lock().unwrap();
            state.closing = true;
            state.active.clone()
        };
        for done in active {
            let _ = done.subscribe().wait_for(|done| *done).await;
        }
    }
}
fn vault_path(service: &AccountService) -> std::path::PathBuf {
    service.env.home.join(".hangar/auth/openai-codex.json")
}
fn read_json(path: &Path) -> Option<Value> {
    if !storage::real_file(path) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 65536 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}
fn has_auth(path: &Path) -> bool {
    read_json(&path.join("auth.json")).is_some_and(|value| {
        value["tokens"]["refresh_token"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
            || value["OPENAI_API_KEY"]
                .as_str()
                .is_some_and(|t| !t.is_empty())
    })
}
fn claims(access: &str) -> Value {
    access
        .split('.')
        .nth(1)
        .and_then(|part| URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}
fn tokens(response: &Value) -> Result<Value, &'static str> {
    let access = response["access_token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("device_tokens_invalid")?;
    let refresh = response["refresh_token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("device_tokens_invalid")?;
    let claims = claims(access);
    let expiry = claims["exp"].as_i64().unwrap_or_else(|| {
        chrono::Utc::now().timestamp() + response["expires_in"].as_i64().unwrap_or(0)
    });
    Ok(
        json!({"access":access,"refresh":refresh,"id_token":response["id_token"].as_str().unwrap_or(""),
        "expires_ms":expiry.saturating_mul(1000),
        "account_id":claims["https://api.openai.com/auth"]["chatgpt_account_id"].as_str().unwrap_or(""),
        "plano":claims["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str().unwrap_or("")}),
    )
}
fn valid_tokens(value: &Value) -> bool {
    ["access", "refresh"]
        .iter()
        .all(|name| value[*name].as_str().is_some_and(|v| !v.is_empty()))
        && value["id_token"].is_string()
        && value["expires_ms"].is_i64()
        && value["account_id"].is_string()
        && value["plano"].is_string()
}
/// Cofre e Codex: destino e pasta reais, sem link.
pub(super) fn atomic_json(path: &Path, value: &Value) -> Result<(), &'static str> {
    write_atomic(path, value, true)
}
/// Pi aceita os destinos vinculados do writer anterior: o link de arquivo é trocado pelo arquivo
/// novo, sem escrever no alvo, e uma pasta vinculada continua vinculada.
pub(super) fn atomic_json_linked(path: &Path, value: &Value) -> Result<(), &'static str> {
    write_atomic(path, value, false)
}
fn write_atomic(path: &Path, value: &Value, strict: bool) -> Result<(), &'static str> {
    let parent = path.parent().ok_or("device_storage_failed")?;
    if strict && std::fs::symlink_metadata(path).is_ok() && !storage::real_file(path) {
        return Err("device_storage_failed");
    }
    std::fs::create_dir_all(parent).map_err(|_| "device_storage_failed")?;
    if !(if strict { storage::real_dir(parent) } else { parent.is_dir() }) {
        return Err("device_storage_failed");
    }
    hangar_core::fs::atomic_write(path, value.to_string().as_bytes())
        .map_err(|_| "device_storage_failed")
}

impl AccountService {
    async fn device_guard(
        &self,
        runtime: Option<&Arc<dyn AccountRuntime>>,
    ) -> Result<(Account, AccountKey, AccountGuard), AccountError> {
        let account = self.resolve(Provider::Codex, "default")?;
        let key =
            AccountKey::new(Provider::Codex, &account.home).map_err(|_| AccountError::io())?;
        let guard = self
            .locks
            .acquire(&key, GuardMode::Exclusive, self.background_deadline(&key))
            .await
            .map_err(|_| AccountError::codex(409, "codex_account_in_use", Some("default")))?;
        if self.device_logins.state.lock().unwrap().closing {
            return Err(AccountError::io());
        }
        if account.home.join("config.toml").exists() {
            let config = std::fs::read_to_string(account.home.join("config.toml"))
                .ok()
                .and_then(|text| text.parse::<toml::Table>().ok())
                .ok_or_else(|| {
                    AccountError::codex(409, "codex_account_auth_storage_invalid", Some("default"))
                })?;
            if config
                .get("cli_auth_credentials_store")
                .is_some_and(|v| v.as_str() != Some("file"))
            {
                return Err(AccountError::codex(
                    409,
                    "codex_account_auth_storage_invalid",
                    Some("default"),
                ));
            }
        }
        if let Some(runtime) = runtime {
            runtime.drain_codex_pool(&account.home).await;
        }
        let facts = self.usage(runtime.map(|r| &**r), &key).await;
        facts.ensure_unused().map_err(|code| {
            AccountError::codex(
                409,
                if code == "account_in_use" {
                    "codex_account_in_use"
                } else {
                    "account_usage_unknown"
                },
                Some("default"),
            )
        })?;
        Ok((account, key, guard))
    }
    async fn propagate_device_guarded(
        &self,
        account: &Account,
        key: &AccountKey,
        invalidator: &CodexInvalidator,
        tokens: &Value,
        guard: AccountGuard,
    ) -> Value {
        let result = if has_auth(&account.home) {
            json!({"ok":true,"motivo":"ja-logado"})
        } else if !storage::real_dir(&account.home) {
            json!({"ok":false,"motivo":"nao-instalado"})
        } else {
            let auth = json!({"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"id_token":tokens["id_token"],
                "access_token":tokens["access"],"refresh_token":tokens["refresh"],"account_id":tokens["account_id"]},
                "last_refresh":chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()});
            match atomic_json(&account.home.join("auth.json"), &auth) {
                Ok(()) => {
                    self.codex_auth.invalidate(key);
                    invalidator.invalidate(key);
                    json!({"ok":true,"motivo":account.home.join("auth.json").to_string_lossy()})
                }
                Err(code) => json!({"ok":false,"motivo":code}),
            }
        };
        let env = self.env.clone();
        let tokens = tokens.clone();
        // A guarda entra no worker por valor e só sai depois de fechado todo o I/O Pi/omp.
        let mut results = tokio::task::spawn_blocking(move || {
            let results = super::secondary_auth::write(&env, &tokens);
            drop(guard);
            results
        })
        .await
        .unwrap_or_else(|_| {
            let failed = json!({"ok":false,"motivo":"armazenamento-indisponivel"});
            json!({"pi":failed,"omp":failed})
        });
        results["codex"] = result;
        results
    }
    pub async fn propagate_device(
        &self,
        runtime: Option<Arc<dyn AccountRuntime>>,
        invalidator: CodexInvalidator,
        import: bool,
    ) -> Result<Value, AccountError> {
        let (done, _) = watch::channel(false);
        {
            let mut state = self.device_logins.state.lock().unwrap();
            if state.closing {
                return Err(AccountError::io());
            }
            state.active.retain(|done| !*done.borrow());
            state.active.push(done.clone());
        }
        let service = self.clone();
        tokio::spawn(async move {
            let result = service
                .propagate_device_owned(runtime, invalidator, import)
                .await;
            done.send_replace(true);
            result
        })
        .await
        .map_err(|_| AccountError::io())?
    }
    async fn propagate_device_owned(
        &self,
        runtime: Option<Arc<dyn AccountRuntime>>,
        invalidator: CodexInvalidator,
        import: bool,
    ) -> Result<Value, AccountError> {
        let (account, key, guard) = self.device_guard(runtime.as_ref()).await?;
        let mut saved = read_json(&vault_path(self)).filter(valid_tokens);
        if saved.is_none()
            && import
            && let Some(auth) = read_json(&account.home.join("auth.json"))
        {
            saved=tokens(&json!({"access_token":auth["tokens"]["access_token"],
                    "refresh_token":auth["tokens"]["refresh_token"],"id_token":auth["tokens"]["id_token"].as_str().unwrap_or("")})).ok();
            if let Some(tokens) = &saved {
                atomic_json(&vault_path(self), tokens).map_err(|_| AccountError::io())?;
            }
        }
        if import {
            return Ok(json!({"cofre":saved.is_some()}));
        }
        Ok(match saved {
            Some(tokens) => {
                self.propagate_device_guarded(&account, &key, &invalidator, &tokens, guard)
                    .await
            }
            None => {
                json!({"codex":{"ok":false,"motivo":"sem-login"},"pi":{"ok":false,"motivo":"sem-login"},"omp":{"ok":false,"motivo":"sem-login"}})
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn strict_destination_refuses_a_dangling_link() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("auth.json");
        std::os::unix::fs::symlink(root.path().join("missing.json"), &path).unwrap();
        assert_eq!(
            atomic_json(&path, &serde_json::json!({"ok": true})),
            Err("device_storage_failed")
        );
        assert!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink(),
            "o link do destino foi trocado por arquivo"
        );
    }
}
