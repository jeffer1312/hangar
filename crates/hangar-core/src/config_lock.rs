//! A trava que o Claude Code usa no `.claude.json` (`proper-lockfile`: a pasta `<arquivo real>.lock`).
//! Sem ela, uma sessão viva da conta que já tinha lido o arquivo regrava a cópia dela por cima.
//! Arquivo que só o Hangar trava usa `lock_owned`, que o sistema solta quando o processo morre.
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Quanto se espera a trava antes de desistir (como o próprio Claude Code faz).
pub const WAIT: Duration = Duration::from_secs(1);
/// Trava mais velha que isto foi largada por um processo morto (o `stale` padrão do `proper-lockfile`).
const STALE: Duration = Duration::from_secs(10);
/// Outro processo segura a trava.
pub const BUSY: &str = "trava ocupada";
/// Trava vencida que não deu para tirar.
pub const LEFTOVER: &str = "trava largada";

/// O erro, com o caminho na frente como os escritores o repassam, é de trava de outro processo: passa
/// sozinho, e quem pode esperar tenta de novo.
pub fn contended(error: &str) -> bool {
    error.ends_with(BUSY) || error.ends_with(LEFTOVER)
}

pub struct ConfigLock(Held);

/// Por que a trava não veio. O texto é o de sempre; o tipo é o que a telemetria lê.
#[derive(Debug)]
pub enum LockError {
    Busy,
    Abandoned,
    Io(std::io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Busy => f.write_str(BUSY),
            LockError::Abandoned => f.write_str(LEFTOVER),
            LockError::Io(error) => error.fmt(f),
        }
    }
}

// Sem `source()`: o texto do `Io` já é o do erro de dentro, e o log o mostraria duas vezes.
impl std::error::Error for LockError {}

impl From<LockError> for String {
    fn from(error: LockError) -> String { error.to_string() }
}

enum Held {
    Dir(PathBuf, Option<SystemTime>),
    // Fechar o arquivo solta a trava.
    File { _handle: File },
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        let Held::Dir(path, created) = &self.0 else { return };
        // Outro processo que a julgou vencida e pegou a dele tem outra data: essa não é nossa para apagar.
        let current = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if created.is_some() && current != *created { return; }
        // Trava que fica para trás segura o Claude Code da conta até ela vencer.
        if let Err(e) = std::fs::remove_dir(path) && e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(lock = %path.display(), error = %e, "trava do .claude.json não saiu; o Claude Code espera ela vencer");
        }
    }
}

pub fn lock_path(file: &Path) -> PathBuf {
    suffixed(file, ".lock")
}

fn suffixed(file: &Path, suffix: &str) -> PathBuf {
    let mut lock = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_owned()).into_os_string();
    lock.push(suffix);
    PathBuf::from(lock)
}

pub fn lock_config(file: &Path) -> Result<ConfigLock, LockError> {
    lock_config_within(file, WAIT)
}

/// `lock_config` com a espera de quem chama.
pub fn lock_config_within(file: &Path, wait: Duration) -> Result<ConfigLock, LockError> {
    let lock = lock_path(file);
    let deadline = Instant::now() + wait;
    let mut reclaimed = false;
    loop {
        match std::fs::create_dir(&lock) {
            Ok(()) => {
                let created = std::fs::metadata(&lock).and_then(|m| m.modified()).ok();
                return Ok(ConfigLock(Held::Dir(lock, created)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Vencida não tem dono vivo: quem a segura renova a data (o Claude Code a cada 5 s).
                // Uma recuperação por chamada, como o `proper-lockfile`.
                if !reclaimed && stale(&lock) {
                    reclaimed = true;
                    if let Err(e) = reclaim(&lock) {
                        tracing::warn!(lock = %lock.display(), error = %e, "trava vencida do .claude.json não saiu");
                        return Err(LockError::Abandoned);
                    }
                    continue;
                }
                if Instant::now() >= deadline { return Err(LockError::Busy); }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(LockError::Io(e)),
        }
    }
}

fn stale(lock: &Path) -> bool {
    std::fs::metadata(lock).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > STALE)
}

/// Tira a trava vencida, como o `proper-lockfile`, mas por troca de nome: entre ver a data e tirar, outro
/// processo pode ter recuperado a trava e posto a dele. A pasta movida é conferida de novo e, ainda nova,
/// volta. Sai inteira: versões antigas gravavam estado dentro dela, e aí nem o `rmdir` do Claude Code a tirava.
fn reclaim(lock: &Path) -> std::io::Result<()> {
    // As etapas da subida disputam a mesma trava vencida: uma de cada vez, e a de trás reconfere para não
    // mover a trava nova da da frente.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if !stale(lock) {
        return Ok(());
    }
    take_if_stale(lock)
}

/// Move a trava, reconfere a data na pasta movida e só então a apaga; ainda nova, volta para o lugar.
fn take_if_stale(lock: &Path) -> std::io::Result<()> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let mut grave = lock.as_os_str().to_owned();
    // Termina em `.lock` para quem procura pastas de conta em `~/.claude*` não a tomar por uma.
    grave.push(format!(".{}-{nanos}.lock", std::process::id()));
    let grave = PathBuf::from(grave);
    match std::fs::rename(lock, &grave) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        moved => moved?,
    }
    if !stale(&grave) {
        return std::fs::rename(&grave, lock);
    }
    // O caminho da trava já está livre; sobra que não sai não segura ninguém.
    if let Err(e) = std::fs::remove_dir_all(&grave) {
        tracing::warn!(lock = %grave.display(), error = %e, "sobra da trava vencida do .claude.json não saiu");
    }
    Ok(())
}

/// Arquivo do Hangar que o Claude Code nunca trava: flock em `<arquivo real>.flock`. Um `kill -9` no
/// meio não deixa trava para trás, ao contrário da pasta de `lock_config`.
pub fn lock_owned(file: &Path) -> Result<ConfigLock, LockError> {
    lock_owned_within(file, WAIT)
}

/// `lock_owned` com a espera de quem chama.
pub fn lock_owned_within(file: &Path, wait: Duration) -> Result<ConfigLock, LockError> {
    let lock = suffixed(file, ".flock");
    let handle = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock).map_err(LockError::Io)?;
    let deadline = Instant::now() + wait;
    loop {
        match handle.try_lock() {
            Ok(()) => return Ok(ConfigLock(Held::File { _handle: handle })),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(TryLockError::WouldBlock) => return Err(LockError::Busy),
            Err(TryLockError::Error(e)) => return Err(LockError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pasta largada por um processo morto não segura a trava do Hangar, e a do flock sai com o dono.
    #[test]
    fn owned_lock_ignores_a_leftover_dir_and_frees_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("computer-control.json");
        std::fs::create_dir(lock_path(&file)).unwrap();
        let held = lock_owned(&file).unwrap();
        assert!(matches!(lock_owned(&file), Err(LockError::Busy)));
        drop(held);
        lock_owned(&file).unwrap();
    }

    #[cfg(unix)]
    fn age(dir: &Path) {
        File::open(dir).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
    }

    /// Trava vencida sai, inclusive com sobras dentro: versões antigas gravavam estado nela como se fosse
    /// a pasta de uma conta, e aí nem o `rmdir` do Claude Code a tirava.
    #[cfg(unix)]
    #[test]
    fn a_stale_lock_is_recovered_even_with_leftovers_inside() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude.json");
        let lock = lock_path(&file);
        std::fs::create_dir_all(lock.join("sessions")).unwrap();
        std::fs::write(lock.join(".hangar-conn.json"), "{}").unwrap();
        age(&lock);
        let held = lock_config(&file);
        assert!(held.is_ok(), "{:?}", held.err());
        assert_eq!(std::fs::read_dir(&lock).unwrap().count(), 0, "a trava nova nasce vazia");
        drop(held);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nada fica para trás");
    }

    /// A trava que outra etapa já recuperou não é mexida.
    #[test]
    fn reclaim_leaves_a_lock_that_is_fresh_again() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_path(&dir.path().join(".claude.json"));
        std::fs::create_dir(&lock).unwrap();
        let before = std::fs::metadata(&lock).unwrap().modified().unwrap();
        reclaim(&lock).unwrap();
        assert_eq!(std::fs::metadata(&lock).unwrap().modified().unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nenhuma cópia ao lado");
    }

    /// Entre julgar a trava vencida e movê-la, outro processo a recuperou e pôs a dele: a pasta movida está
    /// nova e volta, a mesma pasta, com a mesma data.
    #[cfg(unix)]
    #[test]
    fn take_gives_back_a_lock_that_turned_fresh() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_path(&dir.path().join(".claude.json"));
        std::fs::create_dir(&lock).unwrap();
        let before = std::fs::metadata(&lock).unwrap();
        take_if_stale(&lock).unwrap();
        let after = std::fs::metadata(&lock).unwrap();
        assert_eq!((after.ino(), after.modified().unwrap()), (before.ino(), before.modified().unwrap()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nenhuma cópia ao lado");
    }

    /// Trava nova de outro processo continua dele até o prazo.
    #[test]
    fn a_fresh_lock_is_busy_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude.json");
        std::fs::create_dir(lock_path(&file)).unwrap();
        assert!(matches!(lock_config_within(&file, Duration::from_millis(50)), Err(LockError::Busy)));
        assert!(lock_path(&file).is_dir());
    }
}
