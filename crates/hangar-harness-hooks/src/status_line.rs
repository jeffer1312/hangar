//! O `statusLine` do Claude Code que é do Hangar: o subcomando do servidor ou o script Node de antes.
use serde_json::{Value, json};

use crate::{runs_subcommand, tokens};

/// O subcomando gravado no `statusLine` (o mesmo nome do modo de `hangar-claude-statusline`).
pub const MODE: &str = "claude-statusline";
/// O script Node de antes: o Hangar não o traz mais, mas máquina de versão anterior ainda o grava e entende.
pub const LEGACY_SCRIPT: &str = "omniroute-statusline.js";
/// A forma que viaja na configuração compartilhada: a de antes, que toda versão entende, e o destino
/// novo troca pelo subcomando. O `node` vai por um caminho absoluto para o destino pôr o dele no lugar.
pub const PORTABLE: &str = "\"/usr/bin/node\" \"⟦HANGAR⟧/scripts/omniroute-statusline.js\"";

/// O subcomando do servidor atrás de um programa do Hangar.
pub fn is_current(command: &str) -> bool {
    [false, true].into_iter().any(|windows| runs_subcommand(&json!(command), MODE, windows))
}

/// O caminho do script Node de antes, na pasta `scripts` de onde o Hangar o gravava; o mesmo nome noutra pasta é da pessoa.
pub fn legacy_script(command: &str) -> Option<String> {
    [false, true].into_iter().find_map(|windows| {
        let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
        tokens(command, windows).iter().find_map(|token| {
            let path = token.trim_matches(['"', '\'']);
            let mut parts = path.rsplit(separators);
            (parts.next() == Some(LEGACY_SCRIPT) && parts.next() == Some("scripts")).then(|| path.to_owned())
        })
    })
}

pub fn is_legacy(command: &str) -> bool { legacy_script(command).is_some() }

/// A barra gravada é a do Hangar, em qualquer das duas formas.
pub fn is_ours(command: &str) -> bool {
    is_current(command) || is_legacy(command)
}

/// O comando do `statusLine` de um `settings.json` já lido.
pub fn command_of(settings: &Value) -> Option<&str> {
    let status = settings.get("statusLine")?;
    if status.get("type").and_then(Value::as_str) != Some("command") { return None; }
    status.get("command").and_then(Value::as_str)
}

/// Grava `command` no `statusLine` de `settings` (um objeto), com as outras opções dele; `true` quando mudou.
pub fn set(settings: &mut Value, command: &str) -> bool {
    if command_of(settings) == Some(command) { return false; }
    match settings.get_mut("statusLine").and_then(Value::as_object_mut) {
        Some(status) => {
            status.insert("type".into(), json!("command"));
            status.insert("command".into(), json!(command));
        }
        None => settings["statusLine"] = json!({"type": "command", "command": command}),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_forms_of_the_hangar_bar_are_recognized() {
        assert!(is_current(r#""/home/a/.hangar/bin/hangar-hooks" claude-statusline"#));
        assert!(is_current(r#""C:\Users\a\.hangar\bin\hangar-hooks.exe" claude-statusline"#));
        assert!(is_legacy("'/usr/bin/node' '/home/a/.hangar/current/scripts/omniroute-statusline.js'"));
        assert_eq!(legacy_script(r#""C:\Program Files\nodejs\node.exe" "C:\h\scripts\omniroute-statusline.js""#).as_deref(),
            Some(r"C:\h\scripts\omniroute-statusline.js"));
        assert!(is_legacy(PORTABLE));
        assert!(!is_ours("echo claude-statusline"));
        assert!(!is_ours("bash ~/minha-barra.sh"));
        assert!(!is_legacy(r#""node" "/home/u/bin/omniroute-statusline.js""#), "cópia da pessoa noutra pasta");
    }

    #[test]
    fn set_writes_only_when_the_command_differs() {
        let mut settings = json!({"statusLine": {"type": "command", "command": "x", "padding": 1}, "outro": true});
        assert!(!set(&mut settings, "x"));
        assert!(set(&mut settings, "y"));
        assert_eq!(settings["statusLine"], json!({"type": "command", "command": "y", "padding": 1}));
        assert_eq!(settings["outro"], true);
        let mut empty = json!({});
        assert!(set(&mut empty, "y"));
        assert_eq!(command_of(&empty), Some("y"));
    }
}
