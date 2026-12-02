//! Puxa os catálogos de plugins da conta ao fundo. Sem isso o app-server faria a mesma conferência com a
//! sessão aberta e reinstalaria o plugin que mudou, e o Codex recusaria os hooks dele até a reaprovação.
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use hangar_codex_account_sync::schedule;

const TIMEOUT: Duration = Duration::from_secs(120);
const MARKER: &str = ".hangar-marketplaces-upgraded";
const ATTEMPT: &str = ".hangar-marketplaces-attempted";

fn age(home: &Path, marker: &str) -> Option<Duration> {
    std::fs::metadata(home.join(marker)).and_then(|meta| meta.modified()).ok()?.elapsed().ok()
}

fn mark(home: &Path, marker: &str) {
    if let Err(error) = std::fs::write(home.join(marker), b"") {
        tracing::warn!(io_kind = ?error.kind(), marker, "marca da conferência dos catálogos não foi gravada");
    }
}

/// As linhas de catálogo que falharam (o Codex escreve uma por catálogo), até 3, em 200 caracteres.
fn failed_lines(stderr: &str) -> Vec<String> {
    stderr.lines().filter(|line| line.starts_with("Failed to upgrade marketplace")).take(3)
        .map(|line| line.chars().take(200).collect()).collect()
}

/// `env` é o da conta, com `CODEX_HOME`. Diz se conferiu agora.
pub(super) async fn refresh(home: &Path, env: &BTreeMap<String, String>) -> bool {
    refresh_within(home, env, TIMEOUT).await
}

async fn refresh_within(home: &Path, env: &BTreeMap<String, String>, limit: Duration) -> bool {
    if !schedule::catalogs_due(age(home, MARKER), age(home, ATTEMPT)) { return false; }
    let Some(codex) = crate::runtime::process::resolve_program("codex", env) else {
        tracing::info!("codex fora do PATH: catálogos não conferidos");
        return false;
    };
    mark(home, ATTEMPT);
    let mut command = tokio::process::Command::new(codex);
    command.args(["plugin", "marketplace", "upgrade", "--json"]).env_clear().envs(env)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    match tokio::time::timeout(limit, command.output()).await {
        // Código 0 com catálogo que falhou não conta como conferida.
        Ok(Ok(out)) => {
            let failed = failed_lines(&String::from_utf8_lossy(&out.stderr));
            if out.status.success() && failed.is_empty() {
                mark(home, MARKER);
                return true;
            }
            tracing::warn!(code = ?out.status.code(), detail = %failed.first().map_or("", String::as_str), "codex: conferência dos catálogos falhou");
        }
        Ok(Err(error)) => tracing::warn!(kind = ?error.kind(), "codex: conferência dos catálogos não rodou"),
        Err(_) => tracing::warn!("codex: conferência dos catálogos passou do prazo"),
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_lines_are_three_and_cut() {
        let long = "y".repeat(400);
        let stderr = (0..5).map(|i| format!("Failed to upgrade marketplace m{i}: {long}")).chain(["outra linha".into()]).collect::<Vec<_>>().join("\n");
        let failed = failed_lines(&stderr);
        assert_eq!(failed.len(), 3);
        assert!(failed.iter().all(|line| line.chars().count() == 200));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_refresh_runs_in_the_account_home_and_is_not_repeated() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let codex = dir.path().join("codex");
        std::fs::write(&codex, format!("#!/bin/sh\necho \"$*|$CODEX_HOME\" >> '{}'\n[ -n \"$FAIL\" ] && echo 'Failed to upgrade marketplace m' >&2\nexit 0\n", log.display())).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (good, bad) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut env = BTreeMap::from([("PATH".to_owned(), format!("{}:/usr/bin:/bin", dir.path().display())),
            ("CODEX_HOME".to_owned(), good.path().to_string_lossy().into_owned())]);
        assert!(refresh(good.path(), &env).await);
        assert!(!refresh(good.path(), &env).await, "conferida agora");
        env.insert("CODEX_HOME".into(), bad.path().to_string_lossy().into_owned());
        env.insert("FAIL".into(), "1".into());
        assert!(!refresh(bad.path(), &env).await);
        assert!(!refresh(bad.path(), &env).await, "a falha espera");
        assert!(!bad.path().join(MARKER).exists() && bad.path().join(ATTEMPT).exists());
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls, format!("plugin marketplace upgrade --json|{}\nplugin marketplace upgrade --json|{}\n", good.path().display(), bad.path().display()));
    }
}
