//! Sidecar gravado por um processo e lido ou regravado por outro: a trava `<nome>.lock` e a leitura
//! durante a troca. Os casos que o contrato em pytest cobria do lado Python; a leitura que espera a
//! troca do Windows e o leitor que compartilha a exclusão estão nos testes de `fs.rs`.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[test]
fn reading_a_missing_file_returns_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let error = hangar_core::fs::read_replaced(&dir.path().join("ausente.json")).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[cfg(unix)]
#[test]
fn reading_permission_denied_fails_immediately_on_posix() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("a.json");
    std::fs::write(&target, b"{}").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Quem roda como root lê mesmo sem permissão: não há recusa para conferir.
    if std::fs::read(&target).is_ok() { return; }
    let error = hangar_core::fs::read_replaced(&target).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn a_replaced_file_reads_whole() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("s.json");
    hangar_core::fs::atomic_write(&target, br#"{"name": "s", "key": "k"}"#).unwrap();
    hangar_core::fs::atomic_write(&target, br#"{"name": "s", "key": "novo"}"#).unwrap();
    assert_eq!(hangar_core::fs::read_replaced(&target).unwrap(), br#"{"name": "s", "key": "novo"}"#);
}

/// Quem espera a trava só a adquire depois que o outro escritor solta.
#[test]
fn the_lock_waits_for_the_other_writer_to_release() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("s.lock");
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let released = Arc::new(AtomicBool::new(false));
    let holder = {
        let lock = lock.clone();
        let released = released.clone();
        std::thread::spawn(move || {
            let file = hangar_core::fs::lock_file(&lock).unwrap();
            held_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            released.store(true, Ordering::Release);
            drop(file);
        })
    };
    held_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    // Prova determinística de exclusão mútua enquanto o primeiro escritor segura a trava.
    let probe = std::fs::OpenOptions::new().read(true).append(true).open(&lock).unwrap();
    assert!(matches!(probe.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
        "outro escritor não pode adquirir a trava enquanto o primeiro a segura");
    drop(probe);
    let (entering_tx, entering_rx) = std::sync::mpsc::channel();
    let waiter = {
        let lock = lock.clone();
        let released = released.clone();
        std::thread::spawn(move || {
            entering_tx.send(()).unwrap();
            let _mine = hangar_core::fs::lock_file(&lock).unwrap();
            released.load(Ordering::Acquire)
        })
    };
    entering_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    release_tx.send(()).unwrap();
    assert!(waiter.join().unwrap(), "a trava só é adquirida depois da liberação do outro escritor");
    holder.join().unwrap();
}
