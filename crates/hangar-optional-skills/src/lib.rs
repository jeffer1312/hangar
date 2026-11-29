//! Quais skills e agentes do Hangar entram nas sessões conforme o que está ligado nesta máquina.
//!
//! - `whatsapp`: só entra quando o `hangar-whatsapp` está instalado (`~/.hangar/whatsapp-service/install.json`
//!   com o binário presente no disco, o mesmo critério de `hangar-whatsapp::install::current`).
//! - `orquestrar`, `orquestrar-auto`, `provar-tela`: entram por padrão (`true`) e saem quando o dono
//!   desliga a orquestração em `~/.hangar/orchestration-active.json` (`{"enabled": false}`).
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Skills ligadas à instalação do WhatsApp.
pub const WHATSAPP_SKILLS: &[&str] = &["whatsapp"];

/// Skills (e seus agentes) ligadas à orquestração.
pub const ORCHESTRATION_SKILLS: &[&str] = &["orquestrar", "orquestrar-auto", "provar-tela"];

/// Arquivo de estado da orquestração (`{"enabled": true|false}`); ausente significa ligada.
pub fn orchestration_state_path(home: &Path) -> PathBuf {
    home.join(".hangar").join("orchestration-active.json")
}

/// Se a orquestração está ligada nas sessões. Padrão (arquivo ausente): ligada (`true`).
pub fn orchestration_enabled(home: &Path) -> bool {
    let Ok(bytes) = read_if_present(&orchestration_state_path(home)) else {
        return true;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return true;
    };
    value.get("enabled").and_then(serde_json::Value::as_bool).unwrap_or(true)
}

/// Arquivo ausente é o estado normal: o `read_replaced` esperaria ~50 ms por ele no Windows.
fn read_if_present(path: &Path) -> io::Result<Vec<u8>> {
    if !path.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    hangar_core::fs::read_replaced(path)
}

/// Grava o estado da orquestração de forma atômica.
pub fn write_orchestration_enabled(home: &Path, enabled: bool) -> io::Result<()> {
    let path = orchestration_state_path(home);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::json!({ "enabled": enabled });
    hangar_core::fs::atomic_write(&path, body.to_string().as_bytes())
}

/// `true` quando o registro `~/.hangar/whatsapp-service/install.json` aponta para um binário existente.
pub fn whatsapp_installed(home: &Path) -> bool {
    let record = home.join(".hangar").join("whatsapp-service").join("install.json");
    let Ok(bytes) = read_if_present(&record) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let tag_ok = value["tag"].as_str().is_some_and(|t| !t.is_empty());
    let Some(binary) = value["binary"].as_str().filter(|b| !b.is_empty()) else {
        return false;
    };
    tag_ok && fs::metadata(binary).is_ok_and(|meta| meta.is_file())
}

/// Se uma skill entregue pelo Hangar deve ser exposta às sessões desta máquina.
pub fn skill_enabled(home: &Path, name: &str) -> bool {
    if WHATSAPP_SKILLS.contains(&name) {
        return whatsapp_installed(home);
    }
    if ORCHESTRATION_SKILLS.contains(&name) {
        return orchestration_enabled(home);
    }
    true
}

fn normalized(path: &Path) -> PathBuf {
    let path = hangar_core::fs::without_verbatim(path.to_path_buf());
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn path_key(path: &Path) -> String {
    let text = normalized(path).to_string_lossy().into_owned();
    if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else {
        text
    }
}

fn path_under(target: &Path, root: &Path) -> bool {
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let target = path_key(target);
    let root = path_key(root);
    let root = root.trim_end_matches(sep);
    target == root || target.strip_prefix(root).is_some_and(|rest| rest.starts_with(sep))
}

fn resolved_link_target(link_path: &Path) -> Option<PathBuf> {
    let target = hangar_core::fs::without_verbatim(fs::read_link(link_path).ok()?);
    let full = if target.is_absolute() {
        target
    } else {
        link_path.parent()?.join(target)
    };
    Some(normalized(&full))
}

fn points_to_skills_root(link_path: &Path, roots: &[PathBuf]) -> bool {
    let Some(target) = resolved_link_target(link_path) else {
        return false;
    };
    roots.iter().any(|root| path_under(&target, root))
}

fn managed_skills_roots(home: &Path, repo: &Path) -> Vec<PathBuf> {
    let skills_root = normalized(&repo.join("skills"));
    let current_skills = normalized(&hangar_core::paths::current(home).join("skills"));
    let mut managed_roots = vec![skills_root.clone()];
    if path_key(&current_skills) != path_key(&skills_root) {
        managed_roots.push(current_skills);
    }
    if let Ok(canon) = fs::canonicalize(&skills_root) {
        let canon = normalized(&canon);
        if !managed_roots.iter().any(|root| path_key(root) == path_key(&canon)) {
            managed_roots.push(canon);
        }
    }
    managed_roots
}

/// Cópia que o instalador fez sem symlink (Git Bash no Windows), marcada com `.hangar-managed`.
fn is_managed_copy(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
        && path.join(".hangar-managed").is_file()
}

fn is_managed(path: &Path, roots: &[PathBuf]) -> bool {
    points_to_skills_root(path, roots) || is_managed_copy(path)
}

fn remove_managed(path: &Path) -> io::Result<()> {
    if is_managed_copy(path) {
        fs::remove_dir_all(path)
    } else {
        hangar_local_server::link::remove_link(path)
    }
}

/// `true` quando `path` é um symlink ou junction gerenciado pelo Hangar apontando para
/// `repo/skills/` ou `~/.hangar/current/skills/`, ou uma cópia marcada pelo instalador.
pub fn is_managed_skill_link(home: &Path, repo: &Path, path: &Path) -> bool {
    is_managed(path, &managed_skills_roots(home, repo))
}

/// Mantém `~/.claude/skills/` alinhado com as skills habilitadas em `repo/skills/`:
/// cria/atualiza symlinks/junctions das habilitadas e remove apenas links que apontam para
/// `repo/skills/` (ou `~/.hangar/current/skills/`) cuja skill foi desabilitada ou removida do
/// repositório. Nunca sobrescreve pastas ou links pessoais.
pub fn sync_claude_skills(home: &Path, repo: &Path) -> io::Result<()> {
    let skills_root = repo.join("skills");
    if !skills_root.is_dir() {
        return Ok(());
    }
    let current_skills = hangar_core::paths::current(home).join("skills");
    let link_base = if current_skills.is_dir()
        && hangar_core::fs::same_file(&hangar_core::paths::current(home), repo)
    {
        current_skills.clone()
    } else {
        skills_root.clone()
    };
    let managed_roots = managed_skills_roots(home, repo);

    let claude_skills = home.join(".claude").join("skills");
    fs::create_dir_all(&claude_skills)?;

    let mut enabled_sources = Vec::new();
    for entry in fs::read_dir(&skills_root)?.flatten() {
        let path = entry.path();
        if !path.is_dir() || !path.join("SKILL.md").is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if skill_enabled(home, &name) {
            enabled_sources.push((name.clone(), link_base.join(&name)));
        }
    }

    let mut failures = Vec::new();
    // Remove links gerenciados de skills desabilitadas ou removidas do repo.
    for entry in fs::read_dir(&claude_skills)?.flatten() {
        let dst = entry.path();
        if !is_managed(&dst, &managed_roots) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let keep = enabled_sources.iter().any(|(n, _)| n == &name) && dst.exists();
        if !keep && let Err(error) = remove_managed(&dst) {
            failures.push(format!("{}: {error}", dst.display()));
        }
    }

    // Cria/atualiza links das skills habilitadas, preservando entradas pessoais.
    for (name, source) in enabled_sources {
        let dst = claude_skills.join(&name);
        if fs::symlink_metadata(&dst).is_ok() {
            // A cópia só existe porque o link falhou no instalador: trocá-la arriscaria ficar sem nada.
            if !is_managed(&dst, &managed_roots) || is_managed_copy(&dst) {
                continue;
            }
            if resolved_link_target(&dst).is_some_and(|target| path_key(&target) == path_key(&source)) {
                continue;
            }
            if let Err(error) = remove_managed(&dst) {
                failures.push(format!("{}: {error}", dst.display()));
                continue;
            }
        }
        if let Err(error) = hangar_local_server::link::make_link(&normalized(&source), &dst) {
            failures.push(format!("{}: {error}", dst.display()));
        }
    }

    if failures.is_empty() { Ok(()) } else { Err(io::Error::other(failures.join("; "))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_skill(root: &Path, name: &str) {
        let dir = root.join("skills").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
    }

    #[test]
    fn defaults_keep_orchestration_on_and_whatsapp_off() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert!(orchestration_enabled(home));
        assert!(!whatsapp_installed(home));
        assert!(skill_enabled(home, "orquestrar"));
        assert!(skill_enabled(home, "orquestrar-auto"));
        assert!(skill_enabled(home, "provar-tela"));
        assert!(!skill_enabled(home, "whatsapp"));
        assert!(skill_enabled(home, "hangar-preview"));
    }

    #[test]
    fn orchestration_toggle_and_whatsapp_record_control_skills() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write_orchestration_enabled(home, false).unwrap();
        assert!(!orchestration_enabled(home));
        assert!(!skill_enabled(home, "orquestrar"));
        assert!(!skill_enabled(home, "orquestrar-auto"));
        assert!(!skill_enabled(home, "provar-tela"));

        let bin = home.join(".hangar/whatsapp-service/bin/hangar-whatsapp");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, b"ok").unwrap();
        let record = home.join(".hangar/whatsapp-service/install.json");
        fs::write(&record, serde_json::json!({"tag": "v0.1.0", "binary": bin}).to_string()).unwrap();
        assert!(whatsapp_installed(home));
        assert!(skill_enabled(home, "whatsapp"));
    }

    #[cfg(unix)]
    #[test]
    fn sync_claude_skills_filters_optional_and_cleans_removed_without_touching_personal() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let repo = dir.path().join("repo");
        fs::create_dir_all(&home).unwrap();
        mk_skill(&repo, "hangar-preview");
        mk_skill(&repo, "whatsapp");
        mk_skill(&repo, "orquestrar");

        let personal = home.join(".claude/skills/minha-skill");
        fs::create_dir_all(&personal).unwrap();
        fs::write(personal.join("SKILL.md"), "pessoal").unwrap();

        // Link órfão apontando para uma skill removida do repo (ex.: migrar-python-rust).
        std::os::unix::fs::symlink(repo.join("skills/migrar-python-rust"), home.join(".claude/skills/migrar-python-rust")).unwrap();

        sync_claude_skills(&home, &repo).unwrap();
        assert!(home.join(".claude/skills/hangar-preview").is_symlink());
        assert!(home.join(".claude/skills/orquestrar").is_symlink());
        assert!(!home.join(".claude/skills/whatsapp").exists());
        assert!(fs::symlink_metadata(home.join(".claude/skills/migrar-python-rust")).is_err());
        assert!(personal.join("SKILL.md").is_file());

        // Desliga orquestração: o link gerenciado sai.
        write_orchestration_enabled(&home, false).unwrap();
        sync_claude_skills(&home, &repo).unwrap();
        assert!(fs::symlink_metadata(home.join(".claude/skills/orquestrar")).is_err());
        assert!(home.join(".claude/skills/hangar-preview").is_symlink());
    }

    #[test]
    fn installer_copy_is_managed_and_personal_folder_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let repo = dir.path().join("repo");
        mk_skill(&repo, "orquestrar");
        mk_skill(&repo, "hangar-preview");
        let copy = home.join(".claude/skills/orquestrar");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("SKILL.md"), "cópia").unwrap();
        fs::write(copy.join(".hangar-managed"), "").unwrap();
        let personal = home.join(".claude/skills/hangar-preview");
        fs::create_dir_all(&personal).unwrap();
        fs::write(personal.join("SKILL.md"), "pessoal").unwrap();

        write_orchestration_enabled(&home, false).unwrap();
        sync_claude_skills(&home, &repo).unwrap();
        assert!(fs::symlink_metadata(&copy).is_err());
        assert_eq!(fs::read_to_string(personal.join("SKILL.md")).unwrap(), "pessoal");
    }
}
