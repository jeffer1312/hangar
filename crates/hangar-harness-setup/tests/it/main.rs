//! Testes de integração do preparo dos agentes: integração do Codex, hooks, skills, subida e a configuração do Jev.
mod agent_hooks_install;
mod codex_ecc;
mod codex_fingerprints;
mod codex_fragments;
mod codex_normalize;
mod codex_pipeline_round;
mod codex_plugin_edits;
mod codex_plugin_list;
mod codex_plugins;
mod codex_service;
mod codex_skills;
mod codex_stage_sources;
mod codex_trust;
mod harness_health;
mod harness_startup;
mod jev_home;
mod jev_page;
mod jev_startup;

/// Pasta temporária pelo caminho físico, sem o link do macOS nem o prefixo `\\?\` do Windows.
pub fn physical_tempdir() -> tempfile::TempDir {
    let parent = std::env::temp_dir().canonicalize().unwrap();
    #[cfg(windows)]
    let parent = {
        let text = parent.to_str().unwrap();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            std::path::PathBuf::from(format!(r"\\{rest}"))
        } else {
            std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
        }
    };
    tempfile::tempdir_in(parent).unwrap()
}
