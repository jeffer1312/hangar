//! Qual sessão chama, na ordem do script: `--sessao`, a chave do sidecar sem terminal, o carimbo do nascimento
//! (`CP_SESSION_NAME`, só se a sessão ainda se chama assim) e o único cliente humano anexado ao tmux.
use std::path::Path;

use serde_json::Value;

use crate::Cx;
use crate::text::js_str;

/// O nome da sessão, lido uma vez por chamada.
pub(crate) fn session_name(cx: &Cx<'_>) -> Option<String> { cx.name.get_or_init(|| resolve(cx)).clone() }

fn resolve(cx: &Cx<'_>) -> Option<String> {
    if let Some(name) = cx.flags.session.as_deref().filter(|name| !name.is_empty()) {
        return Some(name.to_owned());
    }
    if let Some(name) = headless_name(cx) {
        return Some(name);
    }
    // O carimbo vem do ambiente do pane: `rename-session` não o reescreve, e nome velho endereçaria OUTRA sessão.
    if let Some(stamp) = cx.var("CP_SESSION_NAME")
        && cx.host.tmux(&["has-session", "-t", format!("={stamp}").as_str()]).is_some_and(|run| run.code == 0)
    {
        return Some(stamp.to_owned());
    }
    cx.var("TMUX")?;
    let listed = cx.host.tmux(&["list-clients", "-F", "#{client_control_mode}\t#{session_name}"]).filter(|run| run.code == 0)?;
    attached_client(&String::from_utf8_lossy(&listed.stdout))
}

/// Sessão sem terminal: a chave do sidecar não muda no rename nem no `/clear`.
fn headless_name(cx: &Cx<'_>) -> Option<String> {
    let key = cx.var("CP_SESSION_KEY").or_else(|| cx.var("HANGAR_CANO_KEY"))?;
    ["claude-headless", "codex-sessions"].iter().find_map(|family| owner(&cx.inv.home.join(".hangar").join(family), key))
}

fn owner(dir: &Path, key: &str) -> Option<String> {
    let mut files: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json")).collect();
    files.sort();
    files.into_iter().find_map(|file| {
        let meta: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        (meta["key"].as_str() == Some(key) && truthy(&meta["name"])).then(|| js_str(&meta["name"]))
    })
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        _ => true,
    }
}

/// Clientes humanos (`client_control_mode` 0) de um nome só; linha fora do formato anula.
pub(crate) fn attached_client(text: &str) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for line in text.lines().map(|line| line.trim_end_matches('\r')).filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 2 || !matches!(fields[0], "0" | "1") {
            return None;
        }
        if fields[0] == "0" && !fields[1].is_empty() && !names.contains(&fields[1]) {
            names.push(fields[1]);
        }
    }
    match names.as_slice() {
        [name] => Some((*name).to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::attached_client;

    #[test]
    fn only_one_human_client_names_the_session() {
        assert_eq!(attached_client("1\tobservada"), None, "observador não escolhe navegador");
        assert_eq!(attached_client("1\tobservada\n0\thumana").as_deref(), Some("humana"));
        assert_eq!(attached_client("0\thumana\n0\thumana").as_deref(), Some("humana"));
        assert_eq!(attached_client("0\thumana\n0\toutra"), None);
        assert_eq!(attached_client("\thumana"), None);
        assert_eq!(attached_client("/dev/pts/0: observada: powershell [200x50] (utf8)"), None);
        assert_eq!(attached_client(""), None);
    }
}
