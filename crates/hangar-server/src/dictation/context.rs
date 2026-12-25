//! Identidade e autenticação vêm do destino; nunca da sessão que ficou na tela.
use crate::accounts::environment::AccountEnvironment;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Context {
    pub provider: String,
    pub home: PathBuf,
    pub generation: Option<String>,
    pub session: Option<String>,
    pub env: BTreeMap<String, String>,
    pub settings: Value,
    pub engine: Option<Value>,
    pub jsonl: Option<PathBuf>,
}

/// Arquivo ausente é `Null`; ilegível, grande demais ou corrompido vira `code`, porque perder
/// a autenticação calado faria a organização rodar com outra credencial.
pub(super) fn read_json(path: &Path, code: &'static str) -> Result<Value, &'static str> {
    let failed = |cause: &str| {
        tracing::warn!(code, file = %path.display(), cause, "arquivo da conta de organização do ditado inválido");
        code
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(_) => return Err(failed("unreadable")),
    };
    if bytes.len() > 1024 * 1024 {
        return Err(failed("too_large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| failed("invalid_json"))
}

pub fn account(
    provider: &str,
    home: &Path,
    environment: &AccountEnvironment,
) -> Result<Context, &'static str> {
    if !matches!(provider, "claude" | "codex") {
        return Err("dictation_harness_unsupported");
    }
    let home = home
        .canonicalize()
        .map_err(|_| "dictation_target_missing")?;
    let mut env: BTreeMap<_, _> = environment
        .base
        .iter()
        .filter(|(k, _)| {
            matches!(
                k.to_ascii_uppercase().as_str(),
                "PATH"
                    | "SYSTEMROOT"
                    | "WINDIR"
                    | "TEMP"
                    | "TMP"
                    | "LANG"
                    | "LC_ALL"
                    | "SSL_CERT_FILE"
                    | "SSL_CERT_DIR"
                    | "NODE_EXTRA_CA_CERTS"
            )
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // A conta lê a autenticação no caminho declarado; o auxiliar não descobre o projeto.
    env.insert("HOME".into(), environment.home.to_string_lossy().into());
    env.insert(
        "USERPROFILE".into(),
        environment.home.to_string_lossy().into(),
    );
    env.insert(
        if provider == "codex" {
            "CODEX_HOME"
        } else {
            "CLAUDE_CONFIG_DIR"
        }
        .into(),
        home.to_string_lossy().into(),
    );
    let mut settings = json!({});
    if provider == "claude" {
        let stored = read_json(&home.join("settings.json"), "dictation_settings_unreadable")?;
        for key in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_CUSTOM_HEADERS",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
        ] {
            let value = stored["env"][key]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    (home
                        == environment
                            .claude_base
                            .canonicalize()
                            .unwrap_or_else(|_| environment.claude_base.clone()))
                    .then(|| environment.base.get(key).cloned())
                    .flatten()
                });
            if let Some(value) = value {
                env.insert(key.into(), value);
            }
        }
        if let Some(helper) = stored["apiKeyHelper"].as_str().filter(|h| !h.is_empty()) {
            settings["apiKeyHelper"] = json!(helper);
        }
    }
    Ok(Context {
        provider: provider.into(),
        home,
        generation: None,
        session: None,
        env,
        settings,
        engine: None,
        jsonl: None,
    })
}

