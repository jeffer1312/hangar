//! Comando de uma sessão rodando em outra máquina do dono: o que pode sair, a cópia do projeto lá, a execução fora do
//! servidor e a saída em disco, que a origem retoma de onde parou. O servidor só liga as rotas.
#![forbid(unsafe_code)]

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

pub mod carried;
pub mod choose;
pub mod copies;
pub mod eligible;
pub mod history;
#[cfg(target_os = "linux")]
pub mod locks;
#[cfg(target_os = "linux")]
pub mod offer;
pub mod output;
pub mod packages;
pub mod paths;
pub mod protocol;
pub mod role;
pub mod runs;
#[cfg(target_os = "linux")]
pub mod supervise;
#[cfg(target_os = "linux")]
pub mod turn;
pub mod verdict;

/// `~/.hangar/remote-runs`: cópias, trabalhos em andamento, a fila da memória e o histórico.
pub fn base_dir(home: &Path) -> PathBuf { home.join(".hangar").join("remote-runs") }

/// Cria a pasta e fecha `~/.hangar/remote-runs` às outras pessoas da máquina: há código e saída de projeto ali.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    if let Some(base) = dir.ancestors().find(|folder| folder.ends_with(".hangar/remote-runs")) {
        std::fs::set_permissions(base, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    }
    Ok(())
}

/// Sem contato da origem por este tempo, a executora encerra o comando.
pub const EXECUTOR_PATIENCE: f64 = 90.0;
/// Sem contato com a executora por este tempo, a origem recomeça em casa. Maior que o de lá, para o mesmo teste não
/// correr nas duas.
pub const ORIGIN_PATIENCE: f64 = 150.0;

/// Segundos desde o boot, contando o tempo suspenso: um notebook que dorme não ganha prazo.
#[cfg(target_os = "linux")]
pub fn uptime() -> f64 {
    std::fs::read_to_string("/proc/uptime").ok().and_then(|text| text.split_whitespace().next()?.parse().ok()).unwrap_or_default()
}
#[cfg(not(target_os = "linux"))]
pub fn uptime() -> f64 { 0.0 }

/// A trava, se ninguém a segura.
fn try_lock(path: &Path) -> std::io::Result<Option<File>> {
    // `read`: o Windows recusa a trava num arquivo aberto só para acrescentar.
    let file = File::options().read(true).create(true).append(true).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// O código como o shell o dá: 128 mais o sinal para quem morreu por um.
pub fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) { return 128 + signal; }
    status.code().unwrap_or(1)
}
