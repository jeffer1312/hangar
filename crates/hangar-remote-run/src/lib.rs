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
pub mod manifest;
#[cfg(target_os = "linux")]
pub mod mirror;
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
pub mod sending;
#[cfg(target_os = "linux")]
pub mod supervise;
#[cfg(target_os = "linux")]
pub mod turn;
pub mod verdict;
#[cfg(target_os = "linux")]
mod written;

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

/// As pastas da origem que se refazem ou que só servem durante um envio, e por quantos dias: os resumos já calculados e os
/// pacotes, que têm o código do projeto.
const PASSING: [(&str, u64); 2] = [("seen", 14), ("outgoing", 1)];

/// Apaga o que sobrou nelas de um projeto que saiu ou de um envio que caiu.
pub fn sweep_origin(home: &Path, now: std::time::SystemTime) {
    for (name, days) in PASSING {
        let keep = std::time::Duration::from_secs(days * 24 * 3600);
        for entry in std::fs::read_dir(base_dir(home).join(name)).into_iter().flatten().flatten() {
            let old = entry.metadata().and_then(|meta| meta.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > keep));
            if old { let _ = hangar_core::fs::remove_tree(&entry.path()); }
        }
    }
}

/// Segundos desde o boot, contando o tempo suspenso: um notebook que dorme não ganha prazo.
#[cfg(target_os = "linux")]
pub fn uptime() -> f64 {
    std::fs::read_to_string("/proc/uptime").ok().and_then(|text| text.split_whitespace().next()?.parse().ok()).unwrap_or_default()
}
#[cfg(not(target_os = "linux"))]
pub fn uptime() -> f64 { 0.0 }

/// Uma trava de arquivo, solta quando ela sai.
pub struct Lock(File);

impl Drop for Lock {
    /// Só fechar não basta: um processo que está abrindo tem por um instante uma cópia do arquivo, e a trava duraria até lá.
    fn drop(&mut self) { let _ = self.0.unlock(); }
}

/// A trava, se ninguém a segura.
fn try_lock(path: &Path) -> std::io::Result<Option<Lock>> {
    // `read`: o Windows recusa a trava num arquivo aberto só para acrescentar.
    let file = File::options().read(true).create(true).append(true).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    #[test]
    fn a_package_left_by_a_sending_goes_before_the_digests() {
        let home = tempfile::tempdir().unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for (name, _) in PASSING {
            let left = base_dir(home.path()).join(name).join("x");
            std::fs::create_dir_all(&left).unwrap();
            File::open(left).unwrap().set_modified(at).unwrap();
        }
        let there = |days: u64| {
            sweep_origin(home.path(), at + Duration::from_secs(days * 24 * 3600 + 1));
            PASSING.map(|(name, _)| base_dir(home.path()).join(name).join("x").exists())
        };
        assert_eq!((there(0), there(1), there(14)), ([true, true], [true, false], [false, false]));
    }
}
