//! Leitura e gravação atômica da configuração de troca por limite.

use std::io;
use std::path::{Path, PathBuf};

use hangar_core::fs;

use crate::config::{LimitSwitchConfig, LimitSwitchError, validate};

/// Armazenamento em disco de [`LimitSwitchConfig`].
#[derive(Clone, Debug)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    /// Cria um armazenamento apontando diretamente para `path`.
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Cria um armazenamento no caminho padrão `<home>/.hangar/limit-switch.json`.
    pub fn for_home(home: &Path) -> Self {
        Self::new(home.join(".hangar").join("limit-switch.json"))
    }

    /// Caminho do arquivo de configuração gerenciado por este armazenamento.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Carrega e valida a configuração em disco; quando o arquivo não existe, retorna o padrão.
    ///
    /// # Errors
    ///
    /// - [`LimitSwitchError::Io`] se a leitura do arquivo falhar por outro motivo além de ausência.
    /// - [`LimitSwitchError::InvalidJson`] se o conteúdo não for JSON válido para [`LimitSwitchConfig`].
    /// - [`LimitSwitchError::DuplicateHarness`], [`LimitSwitchError::MissingHarness`] ou
    ///   [`LimitSwitchError::EmptyDisabledAccount`] se a configuração carregada for inválida.
    pub fn load(&self) -> Result<LimitSwitchConfig, LimitSwitchError> {
        match fs::read_replaced(&self.path) {
            Ok(raw) => {
                let config: LimitSwitchConfig = serde_json::from_slice(&raw)?;
                validate(&config)?;
                Ok(config)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok(LimitSwitchConfig::default())
            }
            Err(error) => Err(LimitSwitchError::Io(error)),
        }
    }

    /// Valida e grava a configuração atomicamente no disco.
    ///
    /// # Errors
    ///
    /// - [`LimitSwitchError::DuplicateHarness`], [`LimitSwitchError::MissingHarness`] ou
    ///   [`LimitSwitchError::EmptyDisabledAccount`] se `config` falhar na validação.
    /// - [`LimitSwitchError::InvalidJson`] se a serialização falhar.
    /// - [`LimitSwitchError::Io`] se a criação do diretório ou a gravação atômica falhar.
    pub fn save(&self, config: &LimitSwitchConfig) -> Result<(), LimitSwitchError> {
        validate(config)?;
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(config)?;
        fs::atomic_write(&self.path, &bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Harness;

    #[test]
    fn store_for_home_uses_hangar_directory() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = Store::for_home(home.path());
        assert_eq!(
            store.path(),
            home.path().join(".hangar").join("limit-switch.json")
        );
    }

    #[test]
    fn store_load_returns_default_when_missing() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = Store::for_home(home.path());
        let loaded = store
            .load()
            .expect("arquivo ausente deve retornar configuração padrão");
        assert_eq!(loaded, LimitSwitchConfig::default());
    }

    #[test]
    fn store_save_and_load_round_trip() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = Store::for_home(home.path());
        let expected = LimitSwitchConfig {
            enabled: false,
            allow_cross_harness: false,
            harness_order: vec![
                Harness::Codex,
                Harness::Kimi,
                Harness::Claude,
                Harness::Antigravity,
            ],
            disabled_accounts: vec![
                "claude:/conta-principal".to_owned(),
                "codex:trabalho".to_owned(),
            ],
        };

        store
            .save(&expected)
            .expect("gravação de configuração válida deve funcionar");
        let loaded = store.load().expect("leitura após gravação deve funcionar");
        assert_eq!(loaded, expected);
    }

    #[test]
    fn store_save_rejects_invalid_config_without_writing() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = Store::for_home(home.path());
        let invalid = LimitSwitchConfig {
            harness_order: vec![Harness::Claude, Harness::Codex],
            ..LimitSwitchConfig::default()
        };

        let result = store.save(&invalid);
        assert!(matches!(result, Err(LimitSwitchError::MissingHarness(_))));
        assert!(
            !store.path().exists(),
            "configuração inválida não deve criar arquivo em disco"
        );
    }

    #[test]
    fn store_load_rejects_invalid_json() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = Store::for_home(home.path());
        std::fs::create_dir_all(store.path().parent().expect("parent")).expect("mkdir");
        std::fs::write(store.path(), b"{\"enabled\":").expect("write");

        let result = store.load();
        assert!(matches!(result, Err(LimitSwitchError::InvalidJson(_))));
    }

    #[test]
    fn store_load_rejects_invalid_config_semantics() {
        let home = tempfile::tempdir().expect("tempdir");
        let store = Store::for_home(home.path());
        std::fs::create_dir_all(store.path().parent().expect("parent")).expect("mkdir");
        std::fs::write(
            store.path(),
            br#"{"harness_order":["claude","claude","codex","kimi"]}"#,
        )
        .expect("write");

        let result = store.load();
        assert!(matches!(
            result,
            Err(LimitSwitchError::DuplicateHarness(Harness::Claude))
        ));
    }
}
