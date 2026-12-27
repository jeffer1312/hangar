//! Aliases de instruções, com autoria durável e preservação de alterações externas.
use super::files::Error;
use crate::config_sync::runtime::RuntimeConfig;
use std::path::Path;
pub use super::instructions_imports::imported;
pub use hangar_codex_instructions::limit;

pub async fn prepare(
    config: &RuntimeConfig,
    codex_home: &Path,
    cwd: Option<&Path>,
    force: bool,
) -> Result<(), Error> {
    if !force && !super::sync_enabled(config) {
        return Ok(());
    }
    let _lock = lock(codex_home).await?;
    let source = super::instructions_alias::source(&config.env.home.join(".claude"))?;
    super::instructions_alias::apply(
        &codex_home.join("AGENTS.override.md"),
        source.as_deref(),
        &codex_home.join(".hangar-instrucoes"),
        &config.env,
    )?;
    super::instructions_projects::prepare(&config.env, codex_home, cwd).await
}

pub async fn prepare_project(
    config: &RuntimeConfig,
    codex_home: &Path,
    cwd: &Path,
    force: bool,
) -> Result<(), Error> {
    if !force && !super::sync_enabled(config) {
        return Ok(());
    }
    let _lock = lock(codex_home).await?;
    super::instructions_projects::prepare(&config.env, codex_home, Some(cwd)).await
}

async fn lock(codex_home: &Path) -> Result<std::fs::File, Error> {
    super::instructions_lock::acquire(codex_home, tokio::time::sleep)
        .await
        .map_err(Into::into)
}
