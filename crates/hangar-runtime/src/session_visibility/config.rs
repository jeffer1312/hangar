//! A ocultação automática como está no disco (`~/.hangar/session-auto-hide.json`).
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoHide { pub enabled: bool, pub after_minutes: u32, #[serde(default)] pub sleep: Sleep }

impl Default for AutoHide {
    fn default() -> Self { Self { enabled: false, after_minutes: 180, sleep: Sleep::default() } }
}

/// Prazo para fechar o processo da sessão oculta e parada; ela acorda na próxima mensagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sleep { pub enabled: bool, pub after_minutes: u32 }

impl Default for Sleep {
    fn default() -> Self { Self { enabled: false, after_minutes: 1440 } }
}

/// De 1 min (verificação manual) a 7 dias; a tela só oferece horas inteiras.
pub const MAX_MINUTES: u32 = 7 * 24 * 60;

pub fn in_range(minutes: u32) -> bool { (1..=MAX_MINUTES).contains(&minutes) }

pub fn path(home: &Path) -> PathBuf { home.join(".hangar").join("session-auto-hide.json") }

/// Ausente = o padrão; ilegível é erro, para um "desligado" nunca aparecer no lugar do que foi gravado.
pub fn load(home: &Path) -> io::Result<AutoHide> {
    let file = path(home);
    // Lido a cada rodada da lista e quase sempre ausente: a espera do Windows fica para o arquivo que existe.
    if !file.exists() { return Ok(AutoHide::default()); }
    match crate::runtime::queue::read_replaced(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(AutoHide::default()),
        Err(error) => Err(error),
    }
}

pub fn save(home: &Path, value: &AutoHide) -> io::Result<()> {
    let file = path(home);
    std::fs::create_dir_all(file.parent().ok_or_else(|| io::Error::other("pasta ausente"))?)?;
    crate::runtime::queue::atomic_write(&file, &serde_json::to_vec(value)?)
}
