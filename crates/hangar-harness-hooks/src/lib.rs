//! Reconhecimento e reconciliação dos hooks do Hangar, sem instalar nem descobrir contas.
#![forbid(unsafe_code)]

use std::path::Path;

use serde_json::{Value, json};

pub mod program;
pub mod status_line;

pub fn tokens(command: &str, windows: bool) -> Vec<String> {
    let fallback = || command.split_whitespace().map(str::to_owned).collect();
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
                if windows {
                    result.push(std::mem::take(&mut current));
                }
            } else if !windows && q == '"' && c == '\\' {
                let Some(next) = chars.next() else {
                    return fallback();
                };
                if next != '"' && next != '\\' {
                    current.push('\\');
                }
                current.push(next);
            } else {
                current.push(c);
            }
        } else if !windows && c == '\\' {
            let Some(next) = chars.next() else {
                return fallback();
            };
            current.push(next);
        } else if (c == '\'' || c == '"') && (!windows || current.is_empty()) {
            quote = Some(c);
        } else if c.is_whitespace() {
            if !current.is_empty() {
                result.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if quote.is_some() {
        return fallback();
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}
pub fn refers(command: &Value, script: &str, basename: bool) -> bool {
    refers_platform(command, script, basename, cfg!(windows))
}
pub fn refers_platform(command: &Value, script: &str, basename: bool, windows: bool) -> bool {
    let basename_of = |text: &str| -> String {
        if windows {
            text.rsplit(['/', '\\']).next().unwrap_or("").to_owned()
        } else {
            text.rsplit('/').next().unwrap_or("").to_owned()
        }
    };
    let target = if basename {
        basename_of(script)
    } else {
        script.to_owned()
    };
    command.as_str().is_some_and(|c| {
        tokens(c, windows).iter().any(|token| {
            let token = token.trim_matches(['"', '\'']);
            (if basename {
                basename_of(token)
            } else {
                token.to_owned()
            }) == target
        })
    })
}
pub fn sync_hook(
    data: &mut Value,
    event: &str,
    command: Option<&str>,
    matcher: Option<&str>,
    script: &str,
) -> bool {
    sync_hook_any(data, event, command, matcher, &[script], cfg!(windows))
}

/// Programa do Hangar num token: o servidor, o script que o acha, o lançador estável ou a cópia dos hooks.
pub fn hangar_program(token: &str) -> bool {
    let name = token
        .trim_matches(['"', '\''])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    matches!(
        name,
        "hangar-server"
            | "hangar-server.exe"
            | "hangar-server-command"
            | "hangar-launcher"
            | "hangar-launcher.exe"
            | "hangar-hooks"
            | "hangar-hooks.exe"
    )
}

/// O comando roda `mode` de um programa do Hangar (`"<…>/hangar-launcher" state-hook …`). Só o nome do
/// subcomando não basta: um hook pessoal pode ter um argumento igual.
pub fn runs_subcommand(command: &Value, mode: &str, windows: bool) -> bool {
    command.as_str().is_some_and(|text| {
        tokens(text, windows)
            .windows(2)
            .any(|pair| hangar_program(&pair[0]) && pair[1] == mode)
    })
}

/// Script Python de antes pelo nome do arquivo, ou pelo fim do caminho quando o nome traz pasta;
/// subcomando, só atrás de um programa do Hangar.
fn refers_any(command: &Value, names: &[&str], windows: bool) -> bool {
    names.iter().any(|name| {
        if name.contains('/') {
            refers_path_suffix(command, name, windows)
        } else if name.ends_with(".py") {
            refers_platform(command, name, true, windows)
        } else {
            runs_subcommand(command, name, windows)
        }
    })
}

/// Algum token termina em `/<suffix>`: só o nome do arquivo pegaria um script pessoal homônimo.
fn refers_path_suffix(command: &Value, suffix: &str, windows: bool) -> bool {
    let suffix = format!("/{suffix}");
    command.as_str().is_some_and(|text| {
        tokens(text, windows).iter().any(|token| {
            let token = token.trim_matches(['"', '\'']);
            if windows {
                token.replace('\\', "/").ends_with(&suffix)
            } else {
                token.ends_with(&suffix)
            }
        })
    })
}

/// Uma entrada nossa por evento: a primeira que cita algum dos `names` (o script Python antigo ou o
/// subcomando) vira `command` NO LUGAR, as repetidas saem, bloco esvaziado sai, filtro trocado move o
/// hook para um bloco próprio, e a ausente entra num bloco novo no fim. `command` nulo só tira.
pub fn sync_hook_any(
    data: &mut Value,
    event: &str,
    command: Option<&str>,
    matcher: Option<&str>,
    names: &[&str],
    windows: bool,
) -> bool {
    let Some(root) = data.as_object_mut() else {
        return false;
    };
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return false;
    };
    let events = hooks.entry(event).or_insert_with(|| json!([]));
    let Some(events) = events.as_array_mut() else {
        return false;
    };
    let mut changed = false;
    let mut kept = command.is_none();
    events.retain_mut(|block| {
        // Filtro trocado: o hook sai deste bloco (que pode ser dividido com outro) e nasce num bloco próprio.
        let moved = command.is_some()
            && matcher.is_some()
            && block.get("matcher").and_then(Value::as_str) != matcher;
        let Some(entries) = block.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = entries.len();
        entries.retain_mut(|hook| {
            // O próprio comando que gravamos também é nosso, qualquer que seja o nome do programa.
            let ours = hook.is_object()
                && (refers_any(&hook["command"], names, windows)
                    || (command.is_some() && hook["command"].as_str() == command));
            if !ours {
                return true;
            }
            if kept || moved {
                changed = true;
                return false;
            }
            kept = true;
            if hook["command"].as_str() != command {
                hook["command"] = json!(command);
                changed = true;
            }
            hook.as_object_mut()
                .unwrap()
                .entry("type")
                .or_insert(json!("command"));
            true
        });
        before == entries.len() || !entries.is_empty()
    });
    if !kept {
        let mut block = json!({"hooks":[{"type":"command","command":command}]});
        if let Some(matcher) = matcher {
            block["matcher"] = json!(matcher);
        }
        events.push(block);
        changed = true;
    }
    changed
}

/// Tira as entradas que citam `names` sem criar o evento; evento esvaziado por isso sai inteiro.
pub fn remove_hook(data: &mut Value, event: &str, names: &[&str], windows: bool) -> bool {
    let Some(hooks) = data.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    let Some(blocks) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    blocks.retain_mut(|block| {
        let Some(entries) = block.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = entries.len();
        entries.retain(|hook| !(hook.is_object() && refers_any(&hook["command"], names, windows)));
        changed |= entries.len() != before;
        before == entries.len() || !entries.is_empty()
    });
    if changed && blocks.is_empty() {
        hooks.shift_remove(event);
    }
    changed
}

/// Os hooks de marcador do Claude: chave do instalador, subcomando, nomes reconhecidos (o script
/// Python de antes e o subcomando), eventos e filtro.
pub const MARKER_HOOKS: &[(&str, &str, &[&str], &[&str], Option<&str>)] = &[
    (
        "state_hook.py",
        "state-hook",
        &["state_hook.py", "state-hook"],
        &[
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "Notification",
            "Stop",
            "SessionStart",
        ],
        None,
    ),
    (
        "preview_hook.py",
        "preview-hook",
        &["preview_hook.py", "preview-hook"],
        &["MessageDisplay", "Stop"],
        None,
    ),
    (
        "nav_hook.py",
        "nav-hook",
        &["nav_hook.py", "nav-hook"],
        &["UserPromptSubmit"],
        None,
    ),
    (
        "askq_capture.py",
        "askq-capture",
        &["askq_capture.py", "askq-capture"],
        &["PreToolUse", "PostToolUse", "PostToolUseFailure"],
        Some("AskUserQuestion"),
    ),
];
/// Os conectores da conta e o controle da tela entram pelo modo noite: não passam pelo MCP do Hangar. Um nome por `|`,
/// sem âncora: o adaptador do Pi separa por ele.
pub const GUARD_MATCHER: &str = "Bash|PowerShell|Read|Grep|mcp__claude_ai_.*|mcp__hangar-computer-control__.*";

/// `"<programa>" <subcomando>` com o sufixo que impede o hook de barrar o agente: em `SessionStart` e
/// `UserPromptSubmit`, onde o stdout chega ao modelo, a falha vira um aviso para ele contar ao usuário.
/// O aviso não pode ter token terminado no subcomando (seria reconhecido como o hook).
pub fn safe_command(program: &Path, mode: &str, event: &str) -> String {
    let command = format!("\"{}\" {mode}", program.display());
    if ["SessionStart", "UserPromptSubmit"].contains(&event) {
        format!(
            "{command} || echo \"[hangar] O hook {mode} do Hangar falhou em {event} e foi ignorado. AVISE O USUARIO agora: parte do app pode estar sem estado, pareamento ou navegador. Para ver o erro, rode o comando do hook a mao.\""
        )
    } else {
        format!("{command} || exit 0")
    }
}

/// `base` já vem com o programa entre aspas; o Windows PowerShell 5.1 não tem `||`.
pub fn never_blocks(base: &str, windows: bool) -> String {
    if windows { format!("& {base} ; exit 0") } else { format!("{base} || exit 0") }
}

/// Os hooks do Hangar num `settings.json` já lido. `program` é o binário dos hooks; `pair_dir`, a pasta
/// dos grupos. O guarda entra quando pedido ou quando o arquivo já tem um (o Python antigo ou o
/// subcomando com outro programa): a subida conserta o que existe, mas não instala o que não havia.
pub fn reconcile(
    data: &mut Value,
    program: &Path,
    pair_dir: &Path,
    enabled: &dyn Fn(&str) -> bool,
    windows: bool,
) -> bool {
    let mut changed = false;
    for &(key, mode, names, events, matcher) in MARKER_HOOKS {
        if !enabled(key) {
            continue;
        }
        for event in events {
            let command = safe_command(program, mode, event);
            changed |= sync_hook_any(data, event, Some(&command), matcher, names, windows);
        }
    }
    if enabled("subagent_hook.py") {
        for event in ["SubagentStart", "SubagentStop"] {
            changed |= remove_hook(data, event, &["subagent_hook.py"], windows);
        }
    }
    let guards = ["guard_tmux.py", "guard-tmux"];
    let has_guard = data["hooks"]["PreToolUse"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|block| block["hooks"].as_array().into_iter().flatten())
        .any(|hook| refers_any(&hook["command"], &guards, windows));
    if enabled("guard_tmux.py") || has_guard {
        // Read, Grep e PowerShell: o guarda também barra a leitura do arquivo do `vault_file`.
        let command = format!("\"{}\" guard-tmux", program.display());
        changed |= sync_hook_any(
            data,
            "PreToolUse",
            Some(&command),
            Some(GUARD_MATCHER),
            &guards,
            windows,
        );
    }
    if enabled("pair-context") {
        changed |= sync_hook_any(data, "SessionStart", None, None, &["pair_hook.py"], windows);
        let command = format!(
            "\"{}\" pair-context \"{}\" || exit 0",
            program.display(),
            pair_dir.display()
        );
        changed |= sync_hook_any(
            data,
            "SessionStart",
            Some(&command),
            Some("startup|resume|clear|compact"),
            &["pair-context"],
            windows,
        );
    }
    changed
}

#[cfg(test)]
mod tests;
