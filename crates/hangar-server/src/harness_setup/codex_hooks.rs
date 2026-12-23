//! Hooks próprios do Codex: `nav-hook` e `guard-tmux` do `hangar-server`, uma entrada nossa por evento.
//! O hook de estado saiu (a lista do Codex lê o estado nativo). Comando alterado no Codex é hook não
//! aprovado: o lançador e o ator Codex confiam de novo nos pendentes.
use super::hooks::{refers_platform, remove_hook, sync_hook_any};
use serde_json::{Value, json};
use std::{fs, path::Path};

const SYNC_ATTEMPTS: usize = 3;

/// No Windows o Codex roda o hook pelo PowerShell, onde `"exe" "arg"` é erro de sintaxe: `& "exe" …`.
/// O guarda leva o código de saída ao Codex (2 barra); os outros nunca barram.
pub fn command(program: &Path, mode: &str, windows: bool, guard: bool) -> String {
    let base = format!("\"{}\" {mode}", program.display());
    match (windows, guard) {
        (true, true) => format!("& {base} ; exit $LASTEXITCODE"),
        (false, true) => base,
        (_, false) => never_blocks(&base, windows),
    }
}

/// `base` já vem com o programa entre aspas; o Windows PowerShell 5.1 não tem `||`.
pub fn never_blocks(base: &str, windows: bool) -> String {
    if windows { format!("& {base} ; exit 0") } else { format!("{base} || exit 0") }
}

/// `home` = pasta da conta Codex; `user_home` = casa do usuário, onde mora o lançador estável.
pub fn sync(home: &Path, user_home: &Path, windows: bool) -> Result<Vec<String>, String> {
    sync_impl(home, user_home, windows, false)
}

pub fn sync_checked(home: &Path, user_home: &Path, windows: bool) -> Result<Vec<String>, String> {
    sync_impl(home, user_home, windows, true)
}

fn sync_impl(
    home: &Path,
    user_home: &Path,
    windows: bool,
    checked: bool,
) -> Result<Vec<String>, String> {
    // A integração grava o mesmo arquivo: conteúdo que mudou desde a leitura é lido de novo.
    for _ in 0..SYNC_ATTEMPTS {
        if let Some(touched) = sync_once(home, user_home, windows, checked)? {
            return Ok(touched);
        }
    }
    Err("hooks.json mudou durante a escrita".into())
}

/// `None` = o arquivo mudou entre a leitura e a escrita; nada foi gravado.
fn sync_once(
    home: &Path,
    user_home: &Path,
    windows: bool,
    checked: bool,
) -> Result<Option<Vec<String>>, String> {
    if !home.is_dir() {
        return Ok(Some(vec![]));
    }
    let path = home.join("hooks.json");
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) if checked && e.kind() == std::io::ErrorKind::InvalidData => {
            return Err("hooks.json não está em UTF-8".into());
        }
        Err(e) => return Err(e.to_string()),
    };
    let mut data: Value = if crate::accounts::quotas::other::py_strip(&raw).is_empty() {
        json!({})
    } else {
        match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(_) if checked => return Err("hooks.json inválido; hooks preservados".into()),
            Err(_) => return Ok(Some(vec![])),
        }
    };
    if !data.is_object()
        || data
            .get("hooks")
            .is_some_and(|v| !v.is_object())
    {
        return if checked {
            Err("hooks.json inválido; hooks preservados".into())
        } else {
            Ok(Some(vec![]))
        };
    }
    if data.get("hooks").is_none() {
        data["hooks"] = json!({});
    }
    let program = crate::codex_setup::hook_command::hook_server(user_home)?;
    let (allow, _) = crate::codex_setup::hook_command::allow_wrapper()?;
    let touched = reconcile(&mut data, &program, &allow, windows);
    if !touched.is_empty() {
        if !raw.is_empty() {
            let backups = crate::codex_setup::status::root(user_home, home).map_err(|error| error.message)?.join("backups");
            fs::create_dir_all(backups.parent().unwrap_or(&backups)).map_err(|error| error.to_string())?;
            crate::codex_setup::files::backup_version(&path, raw.as_bytes(), &backups).map_err(|error| error.to_string())?;
        }
        let current = match fs::read_to_string(&path) {
            Ok(current) => current,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.to_string()),
        };
        if current != raw {
            return Ok(None);
        }
        let resolved = fs::canonicalize(&path).unwrap_or(path);
        super::files::write_preserving(
            &resolved,
            &format!(
                "{}\n",
                crate::transcript::pyjson::dumps_indent(&data, 2, false)
            ),
        )?;
    }
    Ok(Some(touched))
}

/// Os hooks do Hangar num `hooks.json` já lido; devolve os eventos alterados. `allow` é o programa do
/// `codex-hook-allow` que a integração já grava.
pub fn reconcile(data: &mut Value, program: &Path, allow: &str, windows: bool) -> Vec<String> {
    let mut touched = Vec::new();
    let mut mark = |event: &str, changed: bool| {
        if changed && !touched.iter().any(|e| e == event) {
            touched.push(event.to_owned());
        }
    };
    // O Python só gravou o script na pasta `backend/hooks` do Hangar; homônimo em outra pasta é pessoal.
    let events: Vec<String> = data["hooks"].as_object().map(|events| events.keys().cloned().collect()).unwrap_or_default();
    for event in &events {
        mark(event, remove_hook(data, event, &["backend/hooks/state_hook.py", "state-hook", "pair-context"], windows));
    }
    let nav = command(program, "nav-hook", windows, false);
    mark("UserPromptSubmit", sync_hook_any(data, "UserPromptSubmit", Some(&nav), None, &["backend/hooks/nav_hook.py", "nav-hook"], windows));
    let guard = command(program, "guard-tmux", windows, true);
    mark("PreToolUse", sync_hook_any(data, "PreToolUse", Some(&guard), Some("Bash"), &["backend/hooks/guard_tmux.py", "guard-tmux"], windows));
    let coord_stop = command(program, "coord-stop-hook", windows, false);
    mark("Stop", sync_hook_any(data, "Stop", Some(&coord_stop), None, &["coord-stop-hook"], windows));
    for (event, changed) in repair_foreign(data, allow, windows) {
        mark(&event, changed);
    }
    touched
}

/// O `codex-hook-allow.py` de um checkout, que deixou de existir, passa ao `codex-hook-allow` do servidor.
fn repair_foreign(data: &mut Value, allow: &str, windows: bool) -> Vec<(String, bool)> {
    let mut touched = Vec::new();
    let Some(events) = data.get_mut("hooks").and_then(Value::as_object_mut) else { return touched };
    for (event, groups) in events.iter_mut() {
        for group in groups.as_array_mut().into_iter().flatten() {
            for hook in group.get_mut("hooks").and_then(Value::as_array_mut).into_iter().flatten() {
                let Some(text) = hook.get("command").and_then(Value::as_str).map(str::to_owned) else { continue };
                let replacement = if refers_platform(&json!(text), "codex-hook-allow.py", true, windows) {
                    let single = json!({"hooks": {"PreToolUse": [{"hooks": [hook.clone()]}]}});
                    let fixed = crate::codex_setup::normalize::hooks(&single, allow, "codex-hook-allow", windows);
                    fixed["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().map(str::to_owned)
                } else {
                    None
                };
                if let Some(replacement) = replacement.filter(|replacement| *replacement != text) {
                    hook["command"] = json!(replacement);
                    touched.push((event.clone(), true));
                }
            }
        }
    }
    touched
}
