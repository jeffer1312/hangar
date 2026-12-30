//! Configuração da música em `~/.hangar/music.json`: o último player usado e a escolha manual do seletor.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{code, MusicError, PlayerId};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicConfig {
    /// O ativo quando nada toca.
    pub last_used: Option<PlayerId>,
    /// Escolha do seletor; vale até outro player passar a tocar.
    pub manual: Option<PlayerId>,
}

/// O arquivo da configuração. Ausente é o padrão; ilegível é erro, nunca o padrão, para não esquecer a
/// escolha sobre um arquivo que existe.
#[derive(Clone, Debug)]
pub struct ConfigFile {
    path: PathBuf,
}

impl ConfigFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Lê pelo par do `atomic_write` da gravação: no Windows, a leitura no instante da troca não vira
    /// arquivo ausente.
    ///
    /// # Errors
    ///
    /// `music_config_unreadable` (503) quando o arquivo existe e não se lê ou não é JSON válido.
    pub async fn load(&self) -> Result<MusicConfig, MusicError> {
        let path = self.path.clone();
        let raw = tokio::task::spawn_blocking(move || hangar_core::fs::read_replaced(&path))
            .await
            .map_err(|_| unreadable("a leitura de music.json foi interrompida"))?;
        let raw = match raw {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(MusicConfig::default()),
            Err(error) => return Err(unreadable(format!("music.json não se lê: {:?}", error.kind()))),
        };
        serde_json::from_slice(&raw).map_err(|error| unreadable(format!("music.json inválido: {error}")))
    }

    /// Grava por arquivo temporário e troca, criando a pasta.
    ///
    /// # Errors
    ///
    /// `music_config_unreadable` (503) quando a gravação falha.
    pub async fn save(&self, config: &MusicConfig) -> Result<(), MusicError> {
        let bytes =
            serde_json::to_vec_pretty(config).map_err(|error| unreadable(format!("music.json não serializa: {error}")))?;
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            hangar_core::fs::atomic_write(&path, &bytes)
        })
        .await
        .map_err(|_| unreadable("a gravação de music.json foi interrompida"))?
        .map_err(|error| unreadable(format!("music.json não foi gravado: {:?}", error.kind())))
    }
}

fn unreadable(msg: impl Into<String>) -> MusicError {
    MusicError::new(503, code::CONFIG_UNREADABLE, msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn config_missing_file_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = ConfigFile::new(dir.path().join("music.json")).load().await.unwrap();
        assert_eq!(loaded, MusicConfig { last_used: None, manual: None });
    }

    #[tokio::test]
    async fn config_saves_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hangar").join("music.json");
        let config = MusicConfig {
            last_used: Some(PlayerId("vlc".into())),
            manual: Some(PlayerId("chromium.instance42".into())),
        };
        ConfigFile::new(&path).save(&config).await.unwrap();
        assert_eq!(ConfigFile::new(&path).load().await.unwrap(), config);
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["last_used"], "vlc");
    }

    #[tokio::test]
    async fn config_corrupt_file_is_503_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("music.json");
        std::fs::write(&path, "{\"manual\": ").unwrap();
        let error = ConfigFile::new(&path).load().await.unwrap_err();
        assert_eq!((error.status, error.code), (503, "music_config_unreadable"));
    }
}
