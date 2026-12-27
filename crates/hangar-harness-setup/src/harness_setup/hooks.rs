//! Instalação dos hooks nas contas concretas, sob uma trava compartilhada.
use std::{collections::BTreeSet, fs, sync::Mutex};

use serde_json::{Value, json};

use hangar_accounts_service::accounts::{AccountService, Provider};

pub(super) use hangar_harness_hooks::tokens;

pub use hangar_harness_hooks::{
    MARKER_HOOKS, hangar_program, reconcile, refers_platform, remove_hook, runs_subcommand,
    safe_command, sync_hook_any,
};

static LOCK: Mutex<()> = Mutex::new(());

pub fn sync(service: &AccountService) -> Value {
    sync_report(service).0
}

fn installer_script(name: &str) -> Option<&'static str> {
    Some(match name {
        "ensure_askq_hook_installed" => "askq_capture.py",
        "ensure_state_hooks_installed" => "state_hook.py",
        "ensure_preview_hook_installed" => "preview_hook.py",
        // O hook de subagentes saiu (nada lia o arquivo dele): o instalador agora só o tira.
        "ensure_subagent_hook_installed" => "subagent_hook.py",
        "ensure_pair_hook_installed" => "pair-context",
        "ensure_nav_hook_installed" => "nav_hook.py",
        "ensure_guard_hooks_installed" => "guard_tmux.py",
        _ => return None,
    })
}

pub fn sync_installer(
    service: &AccountService,
    name: &str,
) -> Result<Value, Vec<String>> {
    sync_installers(service, &[name])
}

/// Vários instaladores numa passada: cada `settings.json` é lido e gravado uma vez.
pub fn sync_installers(
    service: &AccountService,
    names: &[&str],
) -> Result<Value, Vec<String>> {
    let scripts = names
        .iter()
        .map(|name| installer_script(name).ok_or_else(|| vec![format!("instalador de hook desconhecido: {name}")]))
        .collect::<Result<Vec<_>, _>>()?;
    let (changes, errors) = sync_report_selected(service, Some(&scripts));
    if errors.is_empty() {
        Ok(changes)
    } else {
        Err(errors)
    }
}

pub(super) fn sync_report(service: &AccountService) -> (Value, Vec<String>) {
    sync_report_selected(service, None)
}

/// As pastas das contas Claude, a principal na frente.
pub(super) fn account_dirs(service: &AccountService, errors: &mut Vec<String>) -> Vec<std::path::PathBuf> {
    // Catálogo e contas marcadas juntos: conta antiga com login e `CP_CLAUDE_CONFIG_DIRS` (que no
    // catálogo substitui a varredura) só vêm dele; as `.claude-<id>` do Hangar, do `snapshot`.
    let catalog: Vec<std::path::PathBuf> = service
        .claude_catalog()
        .map(|rows| {
            rows.as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row["path"].as_str().map(std::path::PathBuf::from))
                .collect()
        })
        .unwrap_or_else(|error| {
            errors.push(format!("descoberta das contas Claude: {error:?}"));
            Vec::new()
        });
    let managed: Vec<std::path::PathBuf> = service
        .snapshot(Provider::Claude)
        .map(|accounts| accounts.into_iter().map(|account| account.home).collect())
        .unwrap_or_else(|error| {
            errors.push(format!("contas Claude do Hangar: {error:?}"));
            Vec::new()
        });
    let mut dirs: Vec<_> = catalog
        .into_iter()
        .chain(managed)
        .chain([service.env.claude_base.clone()])
        .collect();
    dirs.sort_by_key(|d| (d.file_name().is_none_or(|n| n != ".claude"), d.clone()));
    dirs.dedup();
    dirs
}

fn sync_report_selected(
    service: &AccountService,
    selected: Option<&[&str]>,
) -> (Value, Vec<String>) {
    let enabled = |script: &str| selected.is_none_or(|selected| selected.contains(&script));
    let mut errors = Vec::new();
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // O lançador estável: o comando não muda a cada versão (nem acende o Recarregar) e continua
    // existindo na volta de versão.
    let program = match crate::codex_setup::hook_command::hook_server(&service.env.home) {
        Ok(program) => program,
        Err(error) => return (json!({"claude": []}), vec![format!("programa dos hooks: {error}")]),
    };
    let pair_dir = service.env.claude_base.join(".hangar-pair");
    let dirs = account_dirs(service, &mut errors);
    let mut seen = BTreeSet::new();
    let mut touched = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let settings = dir.join("settings.json");
        let path = fs::canonicalize(&settings).unwrap_or(settings);
        if !seen.insert(path.clone()) {
            continue;
        }
        let result = (|| -> Result<bool, String> {
            let text = match fs::read_to_string(&path) {
                Ok(v) => v,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e.to_string()),
            };
            let mut data: Value = if text.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&text).map_err(|e| e.to_string())?
            };
            if !data.is_object()
                || data
                    .get("hooks")
                    .is_some_and(|h| !h.is_object() && (selected.is_some() || !h.is_null()))
            {
                return Err("settings.json inválido; hooks preservados".into());
            }
            if data["hooks"].is_null() {
                data["hooks"] = json!({});
            }
            let changed = reconcile(&mut data, &program, &pair_dir, &enabled, cfg!(windows));
            if changed {
                super::files::write_preserving(
                    &path,
                    &format!(
                        "{}\n",
                        hangar_core::pycompat::pyjson::dumps_indent(&data, 2, false)
                    ),
                )?;
            }
            Ok(changed)
        })();
        match result {
            Ok(true) => touched.push(path),
            Err(error) => {
                tracing::warn!(%error,"Hooks não atualizados");
                errors.push(error);
            }
            _ => {}
        }
    }
    (json!({"claude":touched}), errors)
}
