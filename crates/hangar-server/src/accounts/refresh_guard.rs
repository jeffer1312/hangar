//! Matar um Claude no meio da renovação do token apaga o login da conta: o servidor já trocou o token e
//! o novo não chega ao `.credentials.json`. Quem termina um Claude espera antes a trava de renovação dele.
use crate::terminal_process::{self, CommandTree, OwnedTree};
use std::{path::{Path, PathBuf}, time::Duration};

/// A renovação medida leva menos de 1 s; trava que passa disso é de processo preso.
pub const SETTLE_LIMIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);
const LOCK: &str = ".oauth_refresh.lock";
const OWNER: &str = ".oauth_refresh.lock.owner";
/// O Claude Code renova a data da trava enquanto a segura e toma a de um morto em ~10 s: mais velha que
/// isto é abandonada, mesmo com o pid reaproveitado por outro processo.
const STALE: Duration = Duration::from_secs(20);

/// Espera as renovações de token Claude em curso na máquina terminarem, até [`SETTLE_LIMIT`]. Olha todas
/// as pastas de conta: quem chama não precisa saber de qual conta é o processo que vai matar.
pub async fn settle() {
    settle_in(&account_dirs(), SETTLE_LIMIT).await
}

pub(crate) async fn settle_in(dirs: &[PathBuf], limit: Duration) {
    let deadline = tokio::time::Instant::now() + limit;
    let multi = tokio::runtime::Handle::current().runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread;
    let busy = || dirs.iter().any(|dir| live_lock(dir));
    while if multi { tokio::task::block_in_place(busy) } else { busy() } {
        if tokio::time::Instant::now() >= deadline {
            tracing::warn!(code = "claude_refresh_settle_timeout", "a trava de renovação do Claude não saiu no prazo; o término segue");
            return;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// As pastas `.claude*` da home, a conta base do servidor e as contas fixas (`CP_CLAUDE_CONFIG_DIRS`).
fn account_dirs() -> Vec<PathBuf> {
    let env = super::environment::AccountEnvironment::capture();
    let mut dirs = vec![env.claude_base.clone()];
    for item in env.claude_fixed.split(',').map(str::trim).filter(|item| !item.is_empty()) {
        // "Rótulo:caminho"; no Windows o "C:\" do caminho não é rótulo.
        let pair = item.split_once(':').filter(|(label, tail)| {
            !(cfg!(windows) && label.len() == 1 && label.as_bytes()[0].is_ascii_alphabetic() && tail.starts_with(['\\', '/']))
        });
        dirs.push(PathBuf::from(pair.map_or(item, |(_, path)| path)));
    }
    if let Ok(entries) = std::fs::read_dir(&env.home) {
        dirs.extend(entries.flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".claude"))
            .map(|entry| entry.path())
            .filter(|path| path.is_dir()));
    }
    dirs
}

/// Trava presente cujo dono ainda vive. Sem `.owner` legível conta como viva: o dono pode estar gravando.
fn live_lock(dir: &Path) -> bool {
    let Ok(lock) = std::fs::metadata(dir.join(LOCK)) else { return false };
    if lock.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > STALE) {
        return false;
    }
    let owner = std::fs::read(dir.join(OWNER)).ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|owner| owner["pid"].as_u64())
        .and_then(|pid| u32::try_from(pid).ok());
    owner.is_none_or(crate::runtime::process::probe_alive)
}

/// Um Claude filho com a árvore dele. Parar ou soltar espera a renovação antes de matar: soltar (prazo,
/// pedido cancelado) passa o término para uma tarefa em vez de fechar o Job na hora.
pub struct SettlingChild {
    tree: Option<CommandTree>,
    child: Option<tokio::process::Child>,
    dirs: Option<Vec<PathBuf>>,
}

impl SettlingChild {
    pub fn new(tree: CommandTree, child: tokio::process::Child) -> Self {
        Self { tree: Some(tree), child: Some(child), dirs: None }
    }

    #[cfg(test)]
    fn with_dirs(tree: CommandTree, child: tokio::process::Child, dirs: Vec<PathBuf>) -> Self {
        Self { tree: Some(tree), child: Some(child), dirs: Some(dirs) }
    }

    pub fn child(&mut self) -> &mut tokio::process::Child {
        self.child.as_mut().expect("filho presente até o stop")
    }

    pub async fn stop(mut self) -> Option<std::process::ExitStatus> {
        let (tree, child) = (self.tree.take()?, self.child.take()?);
        end(tree, child, self.dirs.take()).await
    }
}

/// O `finish` da árvore depois da renovação em curso; árvore que já saiu não espera.
pub async fn finish(tree: &mut impl OwnedTree) {
    finish_in(tree, None).await
}

async fn finish_in(tree: &mut impl OwnedTree, dirs: Option<Vec<PathBuf>>) {
    let multi = tokio::runtime::Handle::current().runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread;
    let active = if multi { tokio::task::block_in_place(|| tree.active()) } else { tree.active() };
    if active.unwrap_or(true) {
        settle_in(&dirs.unwrap_or_else(account_dirs), SETTLE_LIMIT).await;
    }
    terminal_process::finish(tree).await;
}

async fn end(mut tree: CommandTree, mut child: tokio::process::Child, dirs: Option<Vec<PathBuf>>) -> Option<std::process::ExitStatus> {
    finish_in(&mut tree, dirs).await;
    child.wait().await.ok()
}

impl Drop for SettlingChild {
    fn drop(&mut self) {
        let (Some(mut tree), Some(child)) = (self.tree.take(), self.child.take()) else { return };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => { runtime.spawn(end(tree, child, self.dirs.take())); }
            // Sem runtime (servidor saindo) não há como esperar.
            Err(_) => { let _ = tree.terminate(); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(".claude-conta");
        std::fs::create_dir(&dir).unwrap();
        (root, dir)
    }

    fn lock(dir: &Path, pid: Option<u32>) {
        std::fs::create_dir(dir.join(LOCK)).unwrap();
        if let Some(pid) = pid {
            std::fs::write(dir.join(OWNER), format!(r#"{{"pid":{pid},"procStart":"1"}}"#)).unwrap();
        }
    }

    fn release_after(dir: &Path, after: Duration) -> tokio::task::JoinHandle<()> {
        let dir = dir.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            std::fs::remove_dir(dir.join(LOCK)).unwrap();
            let _ = std::fs::remove_file(dir.join(OWNER));
        })
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_lock_it_returns_at_once() {
        let (_root, dir) = account();
        let started = tokio::time::Instant::now();
        settle_in(&[dir, PathBuf::from("/pasta/que/nao/existe")], SETTLE_LIMIT).await;
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_lock_is_awaited_until_it_goes() {
        let (_root, dir) = account();
        lock(&dir, Some(std::process::id()));
        let release = release_after(&dir, Duration::from_secs(2));
        let started = tokio::time::Instant::now();
        settle_in(std::slice::from_ref(&dir), SETTLE_LIMIT).await;
        release.await.unwrap();
        let waited = started.elapsed();
        assert!(waited >= Duration::from_secs(2) && waited < Duration::from_secs(2) + POLL * 2, "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_that_never_goes_stops_at_the_limit() {
        let (_root, dir) = account();
        lock(&dir, Some(std::process::id()));
        let started = tokio::time::Instant::now();
        settle_in(&[dir], SETTLE_LIMIT).await;
        let waited = started.elapsed();
        assert!(waited >= SETTLE_LIMIT && waited < SETTLE_LIMIT + POLL * 2, "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_of_a_dead_owner_is_not_awaited() {
        let (_root, dir) = account();
        // Acima de qualquer pid_max: não há processo com esse número.
        lock(&dir, Some(999_999_999));
        let started = tokio::time::Instant::now();
        settle_in(&[dir], SETTLE_LIMIT).await;
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn stopping_a_child_waits_for_the_renewal_before_killing_it() {
        let (_root, dir) = account();
        lock(&dir, Some(std::process::id()));
        let mut command = tokio::process::Command::new("sleep");
        command.arg("30").kill_on_drop(true);
        let mut tree = CommandTree::configure(&mut command).unwrap();
        let child = command.spawn().unwrap();
        tree.attach(&child).unwrap();
        let process = SettlingChild::with_dirs(tree, child, vec![dir.clone()]);
        let release = release_after(&dir, Duration::from_secs(2));
        let started = tokio::time::Instant::now();
        let status = process.stop().await.expect("o filho saiu");
        release.await.unwrap();
        assert!(started.elapsed() >= Duration::from_secs(2), "matou antes de a trava sair: {:?}", started.elapsed());
        assert!(!status.success(), "o filho foi encerrado, não terminou sozinho");
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_without_owner_is_awaited() {
        let (_root, dir) = account();
        lock(&dir, None);
        let release = release_after(&dir, Duration::from_secs(1));
        let started = tokio::time::Instant::now();
        settle_in(std::slice::from_ref(&dir), SETTLE_LIMIT).await;
        release.await.unwrap();
        assert!(started.elapsed() >= Duration::from_secs(1), "{:?}", started.elapsed());
    }
}
