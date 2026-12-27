//! A pasta das preferências do push, pelo mesmo snapshot de Settings do servidor.
use std::path::PathBuf;

fn storage(projects: &str) -> PathBuf {
    let projects = crate::value_coercion::path(projects);
    let parent = projects.parent().unwrap_or(&projects);
    parent.join(".hangar-push")
}

pub(super) fn storage_dir(st: &crate::routes::AppState) -> Result<PathBuf, &'static str> {
    let snapshot = st.settings_snapshot().map_err(|_| "push_config_invalid")?;
    let projects = snapshot
        .value("CP_PROJECTS_DIR")
        .map_err(|_| "push_config_invalid")?;
    Ok(projects
        .as_deref()
        .map(storage)
        .unwrap_or_else(|| st.accounts.env.claude_base.join(".hangar-push")))
}
