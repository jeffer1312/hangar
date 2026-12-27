//! Hooks pessoais do Claude no Codex: a leitura do `settings.json`. A escolha mora no crate da conta.
use super::{files, stage_sources};
use hangar_core::orq_codec::codec;
pub use hangar_codex_account_sync::personal_hooks::{filter, path};
use hangar_codex_account_sync::personal_hooks as choice;
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

pub fn enabled(home: &Path) -> Result<BTreeSet<String>, files::Error> { Ok(choice::enabled(home)?) }

/// Os hooks do `settings.json` do Claude, sem os do Hangar.
fn source(home: &Path) -> Result<Value, files::Error> {
    let settings = files::object(&home.join(".claude/settings.json"))?;
    let hooks = stage_sources::without_app_hooks(settings.get("hooks").unwrap_or(&Value::Null));
    codec::discard(settings);
    Ok(hooks)
}

pub fn list(home: &Path) -> Result<Vec<Value>, files::Error> {
    let hooks = source(home)?;
    let on = enabled(home)?;
    let rows = choice::list(&hooks, &on);
    codec::discard(hooks);
    Ok(rows)
}

/// `Ok(false)` = não existe hook com esse id.
pub fn set(home: &Path, id: &str, on: bool) -> Result<bool, files::Error> {
    let hooks = source(home)?;
    let done = choice::set(home, &hooks, id, on)?;
    codec::discard(hooks);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_hangar_hooks_never_appear() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"},
                {"type": "command", "command": "\"/h/.hangar/bin/hangar-hooks\" guard-tmux"}]}],
        }}).to_string()).unwrap();
        let hooks = list(home).unwrap();
        assert_eq!(hooks.len(), 1);
        assert!(set(home, hooks[0]["id"].as_str().unwrap(), true).unwrap());
        assert_eq!(list(home).unwrap()[0]["enabled"], true);
    }
}
