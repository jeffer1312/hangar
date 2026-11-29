//! Pastas de sessões compartilhadas pela abertura e pela busca no Arquivo.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn text<'a>(env: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> { env.get(key).map(String::as_str).filter(|v| !v.is_empty()) }

/// `omp_dirs.agent_dir`: com perfil, `~/<PI_CONFIG_DIR ou .omp>/profiles/<perfil>/agent`; sem ele, o
/// `PI_CODING_AGENT_DIR` do servidor ou `~/<…>/agent`. `default` é a ausência de perfil.
// ponytail: o OMP_PROFILE/PI_PROFILE do ambiente do servidor não vale para a sessão: o pane só tem o perfil que o spec pôs.
pub fn omp_agent_dir(home: &Path, env: &BTreeMap<String, String>, profile: Option<&str>) -> PathBuf {
    let base = home.join(text(env, "PI_CONFIG_DIR").unwrap_or(".omp"));
    match profile.map(str::trim).filter(|p| !p.is_empty() && *p != "default") {
        Some(p) => base.join("profiles").join(p).join("agent"),
        None => text(env, "PI_CODING_AGENT_DIR").map_or_else(|| base.join("agent"), PathBuf::from),
    }
}

/// `KIMI_CODE_HOME` do servidor ou `~/.kimi-code`.
pub fn kimi_home(home: &Path, env: &BTreeMap<String, String>) -> PathBuf {
    text(env, "KIMI_CODE_HOME").map_or_else(|| home.join(".kimi-code"), PathBuf::from)
}
