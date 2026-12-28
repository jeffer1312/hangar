//! Quem traz de volta o que a pessoa mandou apagar: costuma ser um script que o Claude roda ao abrir a sessão.
use std::{
    io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::config_sync::{entries::place, paths::Roots};

/// Um script de copiar pastas é pequeno; maior que isso é programa ou arquivo empacotado.
const MAX_SCRIPT: u64 = 256 * 1024;

/// O script que grava na pasta da entrada; sem um só, a pasta para onde a entrada aponta. Vale antes de apagá-la.
pub(super) fn source(roots: &Roots, entry: &str) -> Option<String> {
    let at = place(roots, entry)?;
    let claude = Path::new(&roots.claude);
    let folder = at.parent()?.strip_prefix(claude).ok()?.to_str().filter(|folder| !folder.is_empty())?;
    let mut scripts = session_scripts(roots);
    scripts.retain(|path| !path.starts_with(claude.join("skills")) && writes_to(path, folder));
    scripts.dedup();
    let found = match scripts.as_slice() {
        [only] => only.clone(),
        _ => std::fs::read_link(&at).ok().filter(|target| target.is_absolute())?,
    };
    Some(found.to_string_lossy().into_owned())
}

/// Os arquivos citados nos comandos de `SessionStart`.
fn session_scripts(roots: &Roots) -> Vec<PathBuf> {
    let settings = std::fs::read(Path::new(&roots.claude).join("settings.json")).ok();
    let settings: Value = settings.and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
    let groups = settings["hooks"]["SessionStart"].as_array().into_iter().flatten();
    let commands = groups.flat_map(|group| group["hooks"].as_array().into_iter().flatten()).filter_map(|hook| hook["command"].as_str());
    let mut scripts: Vec<PathBuf> = commands
        .flat_map(|command| command.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '&' | '|')))
        .map(|word| {
            let rest = ["~/", "$HOME/", "${HOME}/"].iter().find_map(|home| word.strip_prefix(home));
            rest.map_or_else(|| PathBuf::from(word), |rest| Path::new(&roots.home).join(rest))
        })
        .filter(|path| path.is_absolute() && path.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_SCRIPT))
        .collect();
    scripts.sort();
    scripts
}

fn writes_to(script: &Path, folder: &str) -> bool {
    std::fs::read_to_string(script).is_ok_and(|text| text.replace('\\', "/").contains(&format!(".claude/{folder}")))
}

/// Com tudo de `new` já guardado em `old`, fica só a de antes: um script que traz a pasta a cada sessão encheria o disco de cópias.
/// O hash da entrada não basta para isso: ele ignora `.git` e `node_modules`. Devolve a que fica.
pub(super) fn one_backup(old: &str, new: String) -> String {
    if old.is_empty() || new.is_empty() || old == new || !within(Path::new(&new), Path::new(old)).unwrap_or(false) {
        return new;
    }
    match hangar_core::fs::remove_tree(Path::new(&new)) {
        Ok(()) => old.to_owned(),
        Err(error) => {
            tracing::warn!(%error, "máquina principal: a cópia repetida ficou em {new}");
            new
        }
    }
}

/// Tudo o que há em `new` está em `old`, com o mesmo conteúdo.
fn within(new: &Path, old: &Path) -> io::Result<bool> {
    let (mine, theirs) = (new.symlink_metadata()?, old.symlink_metadata()?);
    if mine.is_symlink() {
        return Ok(theirs.is_symlink() && std::fs::read_link(new)? == std::fs::read_link(old)?);
    }
    if mine.is_dir() {
        if !theirs.is_dir() {
            return Ok(false);
        }
        for entry in std::fs::read_dir(new)? {
            let entry = entry?;
            if !within(&entry.path(), &old.join(entry.file_name()))? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    Ok(theirs.is_file() && mine.len() == theirs.len() && std::fs::read(new)? == std::fs::read(old)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKILL: &str = "claude_skills/skills/x";

    fn machine(command: &str, script: &str) -> (tempfile::TempDir, Roots) {
        let home = tempfile::tempdir().unwrap();
        let path = |rel: &str| home.path().join(rel);
        std::fs::create_dir_all(path(".claude/skills/x")).unwrap();
        std::fs::create_dir_all(path(".claude/hooks")).unwrap();
        std::fs::write(path(".claude/hooks/traz.sh"), script).unwrap();
        let hooks = serde_json::json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}});
        std::fs::write(path(".claude/settings.json"), hooks.to_string()).unwrap();
        let text = |rel: &str| path(rel).to_string_lossy().into_owned();
        let roots = Roots { hangar: text("hangar"), claude: text(".claude"), codex: text(".codex"), home: home.path().to_string_lossy().into_owned() };
        (home, roots)
    }

    #[test]
    fn the_session_script_that_writes_in_the_folder_is_named() {
        let (home, roots) = machine("~/.claude/hooks/traz.sh &", "cp -r repo/* \"$HOME/.claude/skills\"");
        assert_eq!(source(&roots, SKILL), Some(home.path().join(".claude/hooks/traz.sh").to_string_lossy().into_owned()));
        assert_eq!(source(&roots, "claude_agents/agents/y.md"), None, "ele não mexe nos agentes");
        assert_eq!(source(&roots, "claude_plugins/plugin:p@loja"), None);
        let (_home, roots) = machine("~/.claude/hooks/traz.sh", "echo oi");
        assert_eq!(source(&roots, SKILL), None, "um script qualquer não leva a culpa");
    }

    #[test]
    fn a_copy_leaves_only_when_the_first_one_has_everything_in_it() {
        let home = tempfile::tempdir().unwrap();
        let copy = |name: &str, files: &[(&str, &str)]| {
            let root = home.path().join(name);
            for (file, text) in files {
                std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
                std::fs::write(root.join(file), text).unwrap();
            }
            root.to_string_lossy().into_owned()
        };
        let old = copy("1", &[("x/SKILL.md", "a"), ("x/b.md", "b")]);
        let same = copy("2", &[("x/SKILL.md", "a")]);
        assert_eq!(one_backup(&old, same.clone()), old);
        assert!(!Path::new(&same).exists() && Path::new(&old).exists());
        for (name, extra) in [("3", ("x/.git/HEAD", "ref")), ("4", ("x/b.md", "c"))] {
            let new = copy(name, &[("x/SKILL.md", "a"), extra]);
            assert_eq!(one_backup(&old, new.clone()), new);
            assert!(Path::new(&new).exists());
        }
        std::fs::remove_dir_all(&old).unwrap();
        let new = copy("5", &[("x/SKILL.md", "a")]);
        assert_eq!(one_backup(&old, new.clone()), new, "sem a de antes, a nova fica");
        assert!(Path::new(&new).exists());
    }
}
