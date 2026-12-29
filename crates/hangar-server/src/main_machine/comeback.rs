//! Quem traz de volta o que a pessoa mandou apagar: costuma ser um script que o Claude roda ao abrir a sessão.
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};

use crate::config_sync::{
    entries::place,
    paths::{self, Roots},
    source::read_json,
};

/// Um script de copiar pastas é pequeno; maior que isso é programa ou arquivo empacotado.
const MAX_SCRIPT: u64 = 256 * 1024;

/// O script que grava na pasta da entrada; sem um só, a pasta para onde a entrada aponta. Vale antes de apagá-la.
pub(super) fn source(roots: &Roots, entry: &str) -> Option<String> {
    let at = place(roots, entry)?;
    let claude = Path::new(&roots.claude);
    let folder = at.parent()?.strip_prefix(claude).ok()?.to_str().filter(|folder| !folder.is_empty())?;
    let mut writers = session_scripts(roots).into_iter().filter(|path| !path.starts_with(claude.join("skills")) && writes_to(path, folder));
    let found = match (writers.next(), writers.next()) {
        (Some(only), None) => only,
        _ => std::fs::read_link(&at).ok().filter(|target| target.is_absolute())?,
    };
    Some(found.to_string_lossy().into_owned())
}

/// Os arquivos citados nos comandos de `SessionStart`.
fn session_scripts(roots: &Roots) -> BTreeSet<PathBuf> {
    let settings = read_json(&Path::new(&roots.claude).join("settings.json")).unwrap_or_default();
    let groups = settings["hooks"]["SessionStart"].as_array().into_iter().flatten();
    let commands = groups.flat_map(|group| group["hooks"].as_array().into_iter().flatten()).filter_map(|hook| hook["command"].as_str());
    commands
        .flat_map(|command| {
            let marked = ["~/", "$HOME/", "${HOME}/"].iter().fold(paths::canonicalize(command, roots), |text, home| text.replace(home, "⟦HOME⟧/"));
            paths::marked_paths(&marked)
        })
        .map(|marked| PathBuf::from(paths::resolve(&marked, roots)))
        .filter(|path| path.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_SCRIPT))
        .collect()
}

fn writes_to(script: &Path, folder: &str) -> bool {
    std::fs::read_to_string(script).is_ok_and(|text| text.replace('\\', "/").contains(&format!(".claude/{folder}")))
}

/// Com tudo de `new` já guardado em `old`, fica só a de antes: um script que traz a pasta a cada sessão encheria o disco de cópias.
/// O hash da entrada não basta para uma pasta: ele ignora `.git` e `node_modules`. `known`: já se sabe que a de antes basta.
/// Devolve a que fica, ou nada, quando nenhuma existe.
pub(super) fn one_backup(old: &str, new: &str, known: bool) -> String {
    let there = |backup: &str| !backup.is_empty() && Path::new(backup).exists();
    if !there(old) {
        return if there(new) { new.to_owned() } else { String::new() };
    }
    if !there(new) || old == new {
        return old.to_owned();
    }
    if !known && !within(Path::new(new), Path::new(old)).unwrap_or(false) {
        return new.to_owned();
    }
    // Também na falha: a repetida pode ter ficado pela metade.
    if let Err(error) = hangar_core::fs::remove_tree(Path::new(new)) {
        tracing::warn!(%error, "máquina principal: a cópia repetida ficou em {new}");
    }
    old.to_owned()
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
    Ok(theirs.is_file() && hangar_core::fs::same_content(new, old)?)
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
        // Como caminho: no Windows as barras vêm misturadas.
        assert_eq!(source(&roots, SKILL).map(PathBuf::from), Some(home.path().join(".claude/hooks/traz.sh")));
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
        assert_eq!(one_backup(&old, &same, false), old);
        assert!(!Path::new(&same).exists() && Path::new(&old).exists());
        for (name, extra) in [("3", ("x/.git/HEAD", "ref")), ("4", ("x/b.md", "c"))] {
            let new = copy(name, &[("x/SKILL.md", "a"), extra]);
            assert_eq!(one_backup(&old, &new, false), new);
            assert!(Path::new(&new).exists());
        }
        let file = copy("6", &[("json/a.json", "outro estado")]);
        assert_eq!(one_backup(&old, &file, true), old, "o valor já está na de antes");
        assert_eq!(one_backup(&old, "/nao/existe", false), old);
        assert_eq!(one_backup("", "/nao/existe", false), "", "o aviso não aponta para pasta que não existe");
        std::fs::remove_dir_all(&old).unwrap();
        let new = copy("5", &[("x/SKILL.md", "a")]);
        assert_eq!(one_backup(&old, &new, false), new, "sem a de antes, a nova fica");
        assert!(Path::new(&new).exists());
    }
}
