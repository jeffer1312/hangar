//! Matar um Claude no meio da renovação do token apaga o login da conta: o servidor já trocou o token e
//! o novo não chega ao `.credentials.json`. Quem termina um Claude espera antes a trava de renovação dele.
use hangar_core::terminal_process::{self, CommandTree, OwnedTree};
use std::{path::{Path, PathBuf}, time::Duration};

/// A renovação medida leva menos de 1 s; trava que passa disso é de processo preso.
const SETTLE_LIMIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);
const LOCK: &str = ".oauth_refresh.lock";
const OWNER: &str = ".oauth_refresh.lock.owner";
/// O Claude Code renova a data da trava enquanto a segura e toma a de um morto em ~10 s: mais velha que
/// isto é abandonada, mesmo com o pid reaproveitado por outro processo.
const STALE: Duration = Duration::from_secs(20);
/// Trava recém-criada cujo `.owner` ainda é o do dono anterior: o atual não o gravou ainda.
const FRESH: Duration = Duration::from_secs(2);

/// Disco e `/proc` fora da thread do runtime quando ele tem várias.
fn blocking<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// Espera as renovações de token Claude em curso na máquina terminarem, até [`SETTLE_LIMIT`]. Olha todas
/// as pastas de conta: quem chama não precisa saber de qual conta é o processo que vai matar.
pub async fn settle() {
    settle_in(&blocking(account_dirs)).await
}

async fn settle_in(dirs: &[PathBuf]) {
    let deadline = tokio::time::Instant::now() + SETTLE_LIMIT;
    while let Some(dir) = blocking(|| dirs.iter().find(|dir| live_lock(dir)).cloned()) {
        if tokio::time::Instant::now() >= deadline {
            tracing::warn!(code = "claude_refresh_settle_timeout", dir = %dir.display(),
                "a trava de renovação do Claude não saiu no prazo; o término segue");
            return;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// As pastas `.claude*` da home, a conta base do servidor e as contas fixas (`CP_CLAUDE_CONFIG_DIRS`).
fn account_dirs() -> Vec<PathBuf> {
    let env = hangar_core::account_env::AccountEnvironment::capture();
    let mut dirs = vec![env.claude_base.clone()];
    for item in env.claude_fixed.split(',').map(str::trim).filter(|item| !item.is_empty()) {
        // "Rótulo:caminho"; no Windows o "C:\\" do caminho não é rótulo.
        let pair = item.split_once(':').filter(|(label, tail)| {
            !(cfg!(windows) && label.len() == 1 && label.as_bytes()[0].is_ascii_alphabetic() && tail.starts_with(['\\', '/']))
        });
        dirs.push(hangar_core::account_env::expand(pair.map_or(item, |(_, path)| path), &env.home));
    }
    match std::fs::read_dir(&env.home) {
        Ok(entries) => dirs.extend(entries.flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".claude"))
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())),
        Err(error) => if hangar_core::warn_limit::allow(None, "claude_refresh_home_unreadable") {
            tracing::warn!(code = "claude_refresh_home_unreadable", kind = ?error.kind(),
                "home ilegível: a espera da renovação só olha a conta base e as fixas");
        },
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Trava presente cujo dono ainda vive. Sem `.owner` legível conta como viva: o dono pode estar gravando.
fn live_lock(dir: &Path) -> bool {
    let lock = match std::fs::metadata(dir.join(LOCK)) {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        // Sem saber, espera: matar no escuro é o que apaga o login.
        Err(error) => {
            if hangar_core::warn_limit::allow(dir.to_str(), "claude_refresh_lock_unreadable") {
                tracing::warn!(code = "claude_refresh_lock_unreadable", dir = %dir.display(), kind = ?error.kind(),
                    "trava de renovação ilegível; conta como viva");
            }
            return true;
        }
    };
    let locked_at = lock.modified().ok();
    let age = locked_at.and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age > STALE) {
        return false;
    }
    let owner_at = std::fs::metadata(dir.join(OWNER)).and_then(|meta| meta.modified()).ok();
    if age.is_some_and(|age| age < FRESH) && owner_at.zip(locked_at).is_some_and(|(owner, lock)| owner < lock) {
        return true;
    }
    let owner = std::fs::read(dir.join(OWNER)).ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|owner| owner["pid"].as_u64())
        .and_then(|pid| u32::try_from(pid).ok());
    owner.is_none_or(|pid| terminal_process::pid_alive(pid).unwrap_or(true))
}

/// Um Claude filho com a árvore dele. Parar ou soltar espera a renovação antes de matar: soltar (prazo,
/// pedido cancelado) passa o término para uma tarefa em vez de fechar o Job na hora.
pub struct SettlingChild {
    tree: Option<CommandTree>,
    child: Option<tokio::process::Child>,
}

impl SettlingChild {
    pub fn new(tree: CommandTree, child: tokio::process::Child) -> Self {
        Self { tree: Some(tree), child: Some(child) }
    }

    pub fn child(&mut self) -> &mut tokio::process::Child {
        self.child.as_mut().expect("filho presente até o stop")
    }

    /// Cancelado no meio, o `Drop` ainda tem o processo e passa o término para uma tarefa.
    pub async fn stop(mut self) -> Option<std::process::ExitStatus> {
        finish(self.tree.as_mut()?).await;
        let status = self.child.as_mut()?.wait().await.ok();
        self.tree.take();
        self.child.take();
        status
    }
}

/// O `finish` da árvore depois da renovação em curso; árvore que já saiu não espera.
pub async fn finish(tree: &mut impl OwnedTree) {
    finish_in(tree, || blocking(account_dirs)).await
}

async fn finish_in(tree: &mut impl OwnedTree, dirs: impl FnOnce() -> Vec<PathBuf>) {
    // Árvore que já saiu: nada a esperar nem a matar.
    if matches!(blocking(|| tree.active()), Ok(false)) {
        return;
    }
    settle_in(&dirs()).await;
    terminal_process::finish(tree).await;
}

/// Árvore que vai terminar numa tarefa: se a tarefa for descartada antes do fim (servidor saindo), a árvore
/// morre na hora, sem esperar, em vez de deixar os filhos do CLI soltos.
pub struct Armed(Option<CommandTree>);

pub fn arm(tree: CommandTree) -> Armed {
    Armed(Some(tree))
}

impl Drop for Armed {
    fn drop(&mut self) {
        if let Some(tree) = self.0.as_mut() {
            tracing::warn!(code = "claude_killed_unsettled", "término de Claude sem esperar a renovação (servidor saindo)");
            let _ = tree.terminate();
        }
    }
}

pub async fn finish_armed(mut armed: Armed) {
    if let Some(tree) = armed.0.as_mut() {
        finish(tree).await;
    }
    armed.0.take();
}

impl Drop for SettlingChild {
    fn drop(&mut self) {
        let (Some(tree), Some(mut child)) = (self.tree.take(), self.child.take()) else { return };
        let armed = arm(tree);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                finish_armed(armed).await;
                let _ = child.wait().await;
            });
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
            tokio::time::sleep_until(tokio::time::Instant::now() + after).await;
            std::fs::remove_dir(dir.join(LOCK)).unwrap();
            let _ = std::fs::remove_file(dir.join(OWNER));
        })
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_lock_it_returns_at_once() {
        let (_root, dir) = account();
        let started = tokio::time::Instant::now();
        settle_in(&[dir, PathBuf::from("/pasta/que/nao/existe")]).await;
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_lock_is_awaited_until_it_goes() {
        let (_root, dir) = account();
        lock(&dir, Some(std::process::id()));
        let release = release_after(&dir, Duration::from_secs(2));
        let started = tokio::time::Instant::now();
        settle_in(std::slice::from_ref(&dir)).await;
        release.await.unwrap();
        let waited = started.elapsed();
        assert!(waited >= Duration::from_secs(2) && waited < Duration::from_secs(2) + POLL * 2, "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_that_never_goes_stops_at_the_limit() {
        let (_root, dir) = account();
        lock(&dir, Some(std::process::id()));
        let started = tokio::time::Instant::now();
        settle_in(&[dir]).await;
        let waited = started.elapsed();
        assert!(waited >= SETTLE_LIMIT && waited < SETTLE_LIMIT + POLL * 2, "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_of_a_dead_owner_is_not_awaited() {
        let (_root, dir) = account();
        // Acima de qualquer pid_max: não há processo com esse número.
        lock(&dir, Some(999_999_999));
        let started = tokio::time::Instant::now();
        settle_in(&[dir]).await;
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
        let mut child = command.spawn().unwrap();
        tree.attach(&child).unwrap();
        let release = release_after(&dir, Duration::from_secs(2));
        let started = tokio::time::Instant::now();
        finish_in(&mut tree, || vec![dir.clone()]).await;
        let status = child.wait().await.unwrap();
        release.await.unwrap();
        assert!(started.elapsed() >= Duration::from_secs(2), "matou antes de a trava sair: {:?}", started.elapsed());
        assert!(!status.success(), "o filho foi encerrado, não terminou sozinho");
    }

    #[tokio::test(start_paused = true)]
    async fn an_owner_older_than_the_lock_is_not_trusted() {
        let (_root, dir) = account();
        std::fs::write(dir.join(OWNER), r#"{"pid":999999999}"#).unwrap();
        // Data fixa muito antes da trava, que nasce agora.
        let old = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(dir.join(OWNER)).unwrap().set_modified(old).unwrap();
        std::fs::create_dir(dir.join(LOCK)).unwrap();
        let release = release_after(&dir, Duration::from_secs(1));
        let started = tokio::time::Instant::now();
        settle_in(std::slice::from_ref(&dir)).await;
        release.await.unwrap();
        assert!(started.elapsed() >= Duration::from_secs(1), "{:?}", started.elapsed());
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_without_owner_is_awaited() {
        let (_root, dir) = account();
        lock(&dir, None);
        let release = release_after(&dir, Duration::from_secs(1));
        let started = tokio::time::Instant::now();
        settle_in(std::slice::from_ref(&dir)).await;
        release.await.unwrap();
        assert!(started.elapsed() >= Duration::from_secs(1), "{:?}", started.elapsed());
    }
}
