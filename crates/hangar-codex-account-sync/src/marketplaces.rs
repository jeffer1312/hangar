//! Puxa os catálogos de plugins da conta ao fundo. Sem isso o app-server faria a mesma conferência com a
//! sessão aberta e reinstalaria o plugin que mudou, e o Codex recusaria os hooks dele até a reaprovação.
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use crate::schedule;

const TIMEOUT: Duration = Duration::from_secs(120);
const MARKER: &str = ".hangar-marketplaces-upgraded";
const ATTEMPT: &str = ".hangar-marketplaces-attempted";
/// Mais o nome do catálogo: a cópia dele não coube no prazo do Codex, e a data do arquivo é a da falha.
const PAUSED: &str = ".hangar-marketplaces-paused-";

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

/// A cópia do catálogo passou do prazo fixo do Codex: repetir de hora em hora baixa tudo de novo e falha igual.
/// Rede fora falha antes, na consulta da versão, e não entra aqui.
fn too_slow(stderr: &str) -> bool {
    stderr.lines().any(|line| line.starts_with("Failed to upgrade marketplace") && line.contains("git clone marketplace source timed out"))
}

/// A marca de pausa do catálogo; nome que não serve de arquivo nunca pausa.
fn pause_marker(name: &str) -> Option<String> {
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| format!("{PAUSED}{name}"))
}

/// O catálogo grande demais para o prazo do Codex espera antes de ser baixado de novo.
pub fn paused(home: &Path, name: &str) -> bool {
    pause_marker(name).is_some_and(|marker| schedule::catalog_paused(age(home, &marker)))
}

/// Os catálogos Git do `config.toml` da conta; sem o arquivo, nenhum.
fn git_catalogs(home: &Path) -> Result<Vec<String>, String> {
    let raw = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{:?}", error.kind())),
    };
    // Só o tipo: a mensagem do parser cita o texto do arquivo.
    let config: toml::Table = toml::from_str(&raw).map_err(|_| "config.toml inválido".to_owned())?;
    Ok(config.get("marketplaces").and_then(toml::Value::as_table).into_iter().flatten()
        .filter(|(_, market)| market.get("source_type").and_then(toml::Value::as_str) == Some("git"))
        .map(|(name, _)| name.clone()).collect())
}

/// `env` é o da conta, com `CODEX_HOME`. Diz se conferiu agora.
pub async fn refresh(home: &Path, env: &BTreeMap<String, String>) -> bool {
    refresh_within(home, env, TIMEOUT).await
}

async fn refresh_within(home: &Path, env: &BTreeMap<String, String>, limit: Duration) -> bool {
    if !schedule::catalogs_due(age(home, MARKER), age(home, ATTEMPT)) { return false; }
    let Some(codex) = hangar_core::process::resolve_program("codex", env) else {
        tracing::info!("codex fora do PATH: catálogos não conferidos");
        return false;
    };
    mark(home, ATTEMPT);
    let catalogs = match git_catalogs(home) {
        Ok(catalogs) => catalogs,
        Err(error) => {
            tracing::warn!(%error, "codex: catálogos da conta ilegíveis; não conferidos");
            return false;
        }
    };
    let deadline = tokio::time::Instant::now() + limit;
    let mut done = true;
    // Um a um: a falha de um diz de quem é, e não derruba a conferência dos outros.
    for name in catalogs.iter().filter(|name| !paused(home, name)) {
        done &= upgrade(&codex, home, env, name, deadline).await;
    }
    if done { mark(home, MARKER); }
    done
}

async fn upgrade(codex: &Path, home: &Path, env: &BTreeMap<String, String>, name: &str, deadline: tokio::time::Instant) -> bool {
    let mut command = tokio::process::Command::new(codex);
    command.args(["plugin", "marketplace", "upgrade", "--json", "--", name]).env_clear().envs(env)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    match tokio::time::timeout_at(deadline, command.output()).await {
        // Código 0 com catálogo que falhou não conta como conferida.
        Ok(Ok(out)) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let failed = failed_lines(&stderr);
            if out.status.success() && failed.is_empty() { return true; }
            if too_slow(&stderr) && let Some(marker) = pause_marker(name) { mark(home, &marker); }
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

    #[test]
    fn only_a_copy_over_the_deadline_pauses_the_catalog() {
        assert!(too_slow("Failed to upgrade marketplace `big`: git clone marketplace source timed out after 30s: Cloning into 'x'...\nError: 1"));
        assert!(!too_slow("Failed to upgrade marketplace `off`: git ls-remote marketplace source failed with status exit status: 128: fatal"));
        assert_eq!((pause_marker("../x"), pause_marker("")), (None, None));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_catalog_too_slow_to_copy_does_not_hold_the_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (log, codex) = (dir.path().join("log"), dir.path().join("codex"));
        std::fs::write(&codex, format!("#!/bin/sh\necho \"$6\" >> '{}'\n[ \"$6\" = good ] && exit 0\n\
            echo 'Failed to upgrade marketplace `big`: git clone marketplace source timed out after 30s: x' >&2\nexit 1\n", log.display())).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("config.toml"), "[marketplaces.big]\nsource_type = \"git\"\n[marketplaces.good]\nsource_type = \"git\"\n\
            [marketplaces.here]\nsource_type = \"local\"\n").unwrap();
        let env = BTreeMap::from([("PATH".to_owned(), format!("{}:/usr/bin:/bin", dir.path().display()))]);
        assert!(!refresh(home.path(), &env).await);
        assert!(paused(home.path(), "big") && !paused(home.path(), "good"));
        std::fs::remove_file(home.path().join(ATTEMPT)).unwrap();
        assert!(refresh(home.path(), &env).await, "o que sobrou está em dia");
        assert!(home.path().join(MARKER).exists());
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "big\ngood\ngood\n");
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
        for home in [&good, &bad] { std::fs::write(home.path().join("config.toml"), "[marketplaces.m]\nsource_type = \"git\"\n").unwrap(); }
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
        assert_eq!(calls, format!("plugin marketplace upgrade --json -- m|{}\nplugin marketplace upgrade --json -- m|{}\n", good.path().display(), bad.path().display()));
    }
}
