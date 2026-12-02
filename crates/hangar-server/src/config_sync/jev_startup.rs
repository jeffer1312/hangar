//! Migração do Jev na subida: o modelo auxiliar antigo, a chave antiga do Computer Use e o repasse ao MCP.
use std::{collections::BTreeSet, path::Path};

use serde_json::{Map, Value, json};

use super::{
    jev::{env_of, write_typed},
    legacy::{AUX, read_object_typed, text},
    runtime::RuntimeConfig,
    runtime_error::RuntimeError,
};
use crate::accounts::environment::AccountEnvironment;
use crate::orchestration::truthy;
use hangar_computer_control_setup as setup;
use hangar_core::config_lock::contended;
use hangar_core::warn_cause::WarnCause;

/// Código da falha no diário e no log; a subida segue.
pub const FAILURE: &str = "jev_startup_migration_failed";
const MARKER: &str = ".hangar/jev-migrated";
const OLD_KEYS: &str = ".hangar/jev-chave-antiga-computer-use.json";
const KEY: &str = "TYPESAFE_API_KEY";
/// O registro recusado porque a migração da chave ainda não terminou: passa quando ela termina.
pub const NOT_MIGRATED: &str = "a chave do Jev do Computer Use ainda não migrou para a página Jev";

/// Erro da migração com causa fechada para a telemetria e o detalhe para o diário local.
#[derive(Debug)]
pub(crate) struct MigrationError {
    pub(crate) cause: WarnCause,
    pub(crate) message: String,
}

impl MigrationError {
    fn new(cause: &'static str, message: impl Into<String>) -> Self {
        Self { cause: WarnCause::new(cause), message: message.into() }
    }

    fn io(error: &std::io::Error, message: impl Into<String>) -> Self {
        Self { cause: WarnCause::from_io_kind(error.kind()), message: message.into() }
    }

    fn from_setup(error: setup::Error) -> Self {
        Self { cause: error.warn_cause(), message: error.msg }
    }

    fn from_runtime(error: RuntimeError) -> Self {
        Self { cause: error.warn_cause(), message: error.message }
    }

    fn from_pair((cause, message): (WarnCause, String)) -> Self {
        Self { cause, message }
    }
}

impl RuntimeConfig {
    /// Na subida. Cada etapa que falha vai ao diário e ao log, e a seguinte roda mesmo assim. A que parou
    /// na trava de outro processo, antes da última tentativa (`last`), deixa as seguintes e o diário para a
    /// nova tentativa, que refaz tudo em ordem: nenhuma falha vai ao diário duas vezes. Diz se alguma parou nela.
    pub fn startup_jev_migration(&self, last: bool) -> bool {
        // O auxiliar antigo antes do repasse: o repasse reescreve o `LLM_*` de onde ele é lido.
        let steps: [(&'static str, fn(&Self) -> Result<(), MigrationError>); 2] =
            [("auxiliar", Self::migrate_old_aux), ("chave", Self::migrate_old_key)];
        let mut busy = false;
        let mut failed = Vec::new();
        for (step, run) in steps {
            let Err(error) = run(self) else { continue };
            if error.cause == WarnCause::new("lock_busy") || contended(&error.message) {
                busy = true;
                if !last {
                    return true;
                }
            }
            failed.push((step, error));
        }
        for (step, error) in failed {
            report(&self.env, step, error.cause, &error.message);
        }
        busy
    }

    /// O auxiliar de antes da configuração única vira `jev_aux_*`, para quem lê o arquivo cru.
    fn migrate_old_aux(&self) -> Result<(), MigrationError> {
        let current = self.read();
        if AUX.iter().any(|key| current.contains_key(*key)) {
            return Ok(());
        }
        let mut legacy: Map<String, Value> = self
            .legacy_aux_typed(&current, true)
            .map_err(MigrationError::from_pair)?
            .into_iter()
            .filter(|(_, value)| truthy(value))
            .collect();
        if legacy.is_empty() {
            return Ok(());
        }
        // Gravar o auxiliar repassa o Jev ao MCP: com a página vazia, o repasse apagaria a chave que
        // a etapa seguinte ainda ia migrar. Ela vira a do Jev na mesma gravação.
        let key = match self.unmigrated_mcp_key()? {
            Some(key) => {
                legacy.insert("jev_api_key".into(), json!(key));
                key
            }
            None => self.jev_key(),
        };
        self.keep_replaced_keys(&key)?;
        self.apply_checked(&legacy, &BTreeSet::new())
            .map(drop)
            .map_err(MigrationError::from_runtime)
    }

    /// A chave do MCP que a migração única ainda vai levar ao Jev: sem marca e com a página vazia.
    fn unmigrated_mcp_key(&self) -> Result<Option<String>, MigrationError> {
        if self.env.home.join(MARKER).exists() || !text(Some(&self.get("jev_api_key"))).is_empty() {
            return Ok(None);
        }
        Ok(string_key(&self.known_env()?))
    }

    /// A chave que só existia no MCP ou no `settings.json` vira a do Jev, uma vez; depois o MCP recebe o Jev.
    fn migrate_old_key(&self) -> Result<(), MigrationError> {
        let marker = self.env.home.join(MARKER);
        // Sem a marca, chave apagada na página Jev voltaria do MCP ou do settings.json a cada subida.
        if !marker.exists() {
            if text(Some(&self.get("jev_api_key"))).is_empty() {
                let old = match string_key(&self.known_env()?) {
                    Some(key) => Some(key),
                    None => settings_key_typed(&self.env.home.join(".claude/settings.json"))?,
                };
                if let Some(old) = old {
                    self.keep_replaced_keys(&old)?;
                    let change = Map::from_iter([("jev_api_key".to_owned(), json!(old))]);
                    self.apply_checked(&change, &BTreeSet::new())
                        .map_err(MigrationError::from_runtime)?;
                    tracing::info!("chave do Jev do Computer Use virou a configuração única do Jev");
                }
            }
            if let Some(parent) = marker.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| MigrationError::io(&error, error.to_string()))?;
            }
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&marker)
                .map_err(|error| MigrationError::io(&error, format!("{}: {error}", marker.display())))?;
        }
        self.keep_replaced_keys(&self.jev_key())?;
        self.sync_jev_typed().map_err(MigrationError::from_setup)
    }

    /// Antes de o registro reescrever entradas com o env do Jev: a chave que a migração ainda vai levar à
    /// página não sai do MCP, e toda chave trocada fica guardada, como no repasse.
    pub(crate) fn keep_keys_before_register(&self) -> Result<(), MigrationError> {
        if self.unmigrated_mcp_key()?.is_some() {
            return Err(MigrationError::new("not_migrated", NOT_MIGRATED));
        }
        self.keep_replaced_keys(&self.jev_key())
    }

    /// A chave que o repasse grava no MCP.
    fn jev_key(&self) -> String {
        self.get("jev_api_key").as_str().unwrap_or("").trim().to_owned()
    }

    /// `env` da entrada ativa no `~/.claude.json`, senão da guardada. Lido pelo leitor do Computer Use,
    /// o mesmo do escritor: um arquivo que ele grava nunca fica ilegível aqui.
    fn known_env(&self) -> Result<Map<String, Value>, MigrationError> {
        let paths = setup::Paths::new(self.env.home.clone(), Vec::new());
        let main = setup::read_entries(&paths)
            .map_err(MigrationError::from_setup)?
            .into_iter()
            .next()
            .and_then(|file| file.entry);
        match main {
            Some(entry) => env_of(&entry, &paths.main_file())
                .map_err(|msg| MigrationError::new("env_invalid", msg)),
            None => {
                let parked = setup::parked_entry(&paths)
                    .map_err(MigrationError::from_setup)?
                    .unwrap_or_default();
                env_of(&parked, &paths.parked_file())
                    .map_err(|msg| MigrationError::new("env_invalid", msg))
            }
        }
    }

    /// Guarda, por arquivo de origem, a chave do MCP que o próximo repasse troca por `new`.
    fn keep_replaced_keys(&self, new: &str) -> Result<(), MigrationError> {
        // `new` vazio também troca: o repasse tira a chave de quem a tem. Origem ilegível fica de fora: o leitor é o mesmo do repasse, que recusa o mesmo arquivo antes de
        // gravar qualquer um; nenhuma chave é trocada sem a antiga guardada.
        let paths = self
            .computer_use_paths()
            .unwrap_or_else(|_| setup::Paths::new(self.env.home.clone(), Vec::new()));
        let main = paths.main_file();
        let mut sources: Vec<(std::path::PathBuf, Map<String, Value>)> = paths
            .config_files()
            .into_iter()
            .filter_map(|path| {
                let account = path != main;
                let file = setup::read_entry(path, account).ok()?;
                file.entry.map(|entry| (file.path, entry))
            })
            .collect();
        if let Ok(Some(entry)) = setup::parked_entry(&paths) {
            sources.push((paths.parked_file(), entry));
        }
        let replaced: Vec<(String, Value)> = sources
            .iter()
            .filter_map(|(path, entry)| {
                let env = env_of(entry, path).ok()?;
                let old = env.get(KEY).filter(|value| truthy(value))?;
                (text(Some(old)) != new).then(|| (path.to_string_lossy().into_owned(), old.clone()))
            })
            .collect();
        let file = self.env.home.join(OLD_KEYS);
        if keep_old_keys_typed(&file, &replaced)? {
            tracing::warn!(file = %file.display(), "chave do Jev do Computer Use trocada pela da página Jev; a antiga ficou guardada");
        }
        Ok(())
    }
}

/// Diário e log da etapa que falhou; nunca derruba quem chama.
pub fn report(env: &AccountEnvironment, step: &'static str, cause: WarnCause, error: &str) {
    tracing::warn!(
        code = "jev_startup_migration_failed",
        step,
        cause = &cause as &dyn std::error::Error,
        msg = %error,
        "migração do Jev da subida falhou"
    );
    crate::diag::record_blocking(
        crate::diag::diary_dir_in(env).as_deref(),
        &[json!({"evento": "jev.migracao_subida", "nivel": "erro", "etapa": step, "codigo": FAILURE,
            "causa": cause.as_str(), "detalhe": error})],
        "migração do Jev",
    );
}

/// `env.TYPESAFE_API_KEY` do `settings.json`; `env` que não é objeto não tem chave.
pub fn settings_key(path: &Path) -> Result<Option<String>, String> {
    settings_key_typed(path).map_err(|error| error.message)
}

fn settings_key_typed(path: &Path) -> Result<Option<String>, MigrationError> {
    Ok(read_object_typed(path)
        .map_err(MigrationError::from_pair)?
        .get("env")
        .and_then(Value::as_object)
        .and_then(string_key))
}

/// Acrescenta cada chave trocada à lista do arquivo de origem (`{"<arquivo>": ["<chave>", …]}`), 0600,
/// sem apagar nada do que já estava, inclusive o formato antigo de uma chave só. Diz se gravou.
pub fn keep_old_keys(file: &Path, replaced: &[(String, Value)]) -> Result<bool, String> {
    keep_old_keys_typed(file, replaced).map_err(|error| error.message)
}

fn keep_old_keys_typed(file: &Path, replaced: &[(String, Value)]) -> Result<bool, MigrationError> {
    if replaced.is_empty() {
        return Ok(false);
    }
    let link = std::fs::read_link(file).ok();
    let raw = crate::codex_setup::files::read(file).map_err(|error| match &error {
        hangar_codex_instructions::Error::Io(io) => MigrationError::io(io, error.to_string()),
        hangar_codex_instructions::Error::Changed(_) => MigrationError::new("file_changed", error.to_string()),
        hangar_codex_instructions::Error::Displaced(_) => MigrationError::new("file_displaced", error.to_string()),
        hangar_codex_instructions::Error::Invalid(_) => MigrationError::new("config_unreadable", error.to_string()),
    })?;
    let mut kept = read_object_typed(file).map_err(MigrationError::from_pair)?;
    let mut changed = false;
    for (source, old) in replaced {
        let slot = kept.entry(source.clone()).or_insert_with(|| json!([]));
        if !slot.is_array() {
            let previous = slot.take();
            *slot = json!([previous]);
        }
        if let Some(list) = slot.as_array_mut()
            && !list.contains(old)
        {
            list.push(old.clone());
            changed = true;
        }
    }
    if changed {
        write_typed(file, kept, true, raw.as_deref(), link.as_deref())
            .map_err(MigrationError::from_setup)?;
    }
    Ok(changed)
}

fn string_key(env: &Map<String, Value>) -> Option<String> {
    env.get(KEY)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn settings_key_typed_classifies_json_invalid_and_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("broken.json");
        std::fs::write(&broken, b"{invalido").unwrap();
        assert_eq!(settings_key_typed(&broken).unwrap_err().cause.as_str(), "json_invalid");

        let empty = dir.path().join("empty.json");
        std::fs::write(&empty, b"   ").unwrap();
        assert_eq!(settings_key_typed(&empty).unwrap_err().cause.as_str(), "empty_file");
    }

    #[test]
    fn report_emits_closed_code_and_cause_without_leaking_path_or_secret() {
        let dir = tempfile::tempdir().unwrap();
        let env = AccountEnvironment::from_pairs([
            ("HOME", dir.path().to_string_lossy()),
            ("LOCALAPPDATA", dir.path().join("local").to_string_lossy()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let subscriber = tracing_subscriber::registry()
            .with(crate::telemetry_log::layer_for_test(tx));
        tracing::subscriber::with_default(subscriber, || {
            report(
                &env,
                "chave",
                WarnCause::new("json_invalid"),
                "erro ao ler /home/fulano/.claude/settings.json com tsk-secret-key-999999",
            );
        });
        let captured = rx.try_recv().unwrap();
        assert!(captured.message.contains("code=jev_startup_migration_failed"), "{}", captured.message);
        assert!(captured.message.contains("step=chave"), "{}", captured.message);
        assert!(captured.message.contains("cause=json_invalid"), "{}", captured.message);
        assert!(!captured.message.contains("fulano"), "{}", captured.message);
        assert!(!captured.message.contains("tsk-secret"), "{}", captured.message);
    }
}
