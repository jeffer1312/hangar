//! A conta pedida para outra máquina, procurada na lista de contas de lá.
use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::antigravity::DEFAULT_ID;
use hangar_peer_store::client::{PeerClient, PeerError};
use hangar_session_open_policy::AgentProvider;

/// A lista de lá confere o login de cada conta antes de responder, o que passa do prazo comum entre máquinas.
pub(crate) const ACCOUNTS_WAIT: Duration = Duration::from_secs(30);

pub(crate) enum NotFound {
    /// A lista de lá não veio.
    Unread(PeerError),
    /// A lista veio sem a conta, ou com mais de uma que serve: a frase diz quais há.
    Unknown(String),
}

/// O identificador de lá: a pasta (Claude e Antigravity, cuja padrão é `default`) ou o id (Codex).
pub(crate) async fn find(peers: &PeerClient, server: &str, provider: AgentProvider, account: &str) -> Result<String, NotFound> {
    let path = match provider {
        AgentProvider::Antigravity => "/api/antigravity-contas",
        AgentProvider::Codex => "/api/codex-contas",
        _ => "/api/claude-configs",
    };
    let answer = tokio::time::timeout(ACCOUNTS_WAIT, peers.call_opening(server, Method::GET, path, None)).await
        .unwrap_or_else(|_| Err(PeerError::Transport(format!("{server} não respondeu as contas em {} s", ACCOUNTS_WAIT.as_secs()))))
        .map_err(NotFound::Unread)?.unwrap_or(Value::Null);
    if !rows_of(&answer, provider).is_array() {
        return Err(NotFound::Unread(PeerError::Transport(format!("{server} respondeu uma lista de contas ilegível"))));
    }
    pick(&answer, provider, account, server).map_err(NotFound::Unknown)
}

fn rows_of(answer: &Value, provider: AgentProvider) -> &Value {
    if provider == AgentProvider::Antigravity { &answer["contas"] } else { answer }
}

pub(crate) fn pick(answer: &Value, provider: AgentProvider, account: &str, server: &str) -> Result<String, String> {
    let rows = rows_of(answer, provider).as_array().map(Vec::as_slice).unwrap_or_default();
    match provider {
        AgentProvider::Antigravity => antigravity(rows, account, server),
        AgentProvider::Codex => by_id_or_name(rows, ("id", "name"), account, server),
        _ => by_id_or_name(rows, ("path", "label"), account, server),
    }
}

/// O identificador exato vence, depois o nome da pasta (`work` acha `.claude-work`), depois o rótulo. Pasta e rótulo só
/// valem sozinhos: escolher entre duas gastaria a cota da conta errada sem dizer.
fn by_id_or_name(rows: &[Value], (id, label): (&str, &str), account: &str, server: &str) -> Result<String, String> {
    let ids = || rows.iter().filter_map(|row| row[id].as_str());
    let in_folder = |path: &str| {
        let folder = path.rsplit(['/', '\\']).next().unwrap_or_default();
        folder == account || folder.strip_prefix(".claude-") == Some(account)
    };
    if let Some(found) = ids().find(|value| *value == account) { return Ok(found.to_owned()); }
    let mut found: Vec<&str> = ids().filter(|value| in_folder(value)).collect();
    if found.is_empty() {
        found = rows.iter().filter(|row| row[label] == account).filter_map(|row| row[id].as_str()).collect();
    }
    match found.as_slice() {
        [only] => Ok((*only).to_owned()),
        [] => {
            let labels: Vec<&str> = rows.iter().filter_map(|row| row[label].as_str()).collect();
            Err(format!("conta '{account}' não existe em '{server}' — lá há: {}", labels.join(", ")))
        }
        several => Err(format!("o nome '{account}' é de mais de uma conta em '{server}' — use uma destas: {}", several.join(", "))),
    }
}

pub(crate) fn is_antigravity_default(account: &str) -> bool {
    ["", DEFAULT_ID, "padrao", "padrão"].iter().any(|name| account.trim().eq_ignore_ascii_case(name))
}

/// Antigravity pelo nome (`id`), `default`, `.antigravity-<nome>` ou pasta.
fn antigravity(rows: &[Value], account: &str, server: &str) -> Result<String, String> {
    let trimmed = account.trim();
    let default = is_antigravity_default(trimmed);
    let stripped = trimmed.strip_prefix(hangar_antigravity::paths::ACCOUNT_PREFIX).unwrap_or(trimmed);
    for row in rows {
        let (id, folder) = (row["id"].as_str().unwrap_or_default(), row["pasta"].as_str().unwrap_or_default());
        let named = id.eq_ignore_ascii_case(trimmed) || id.eq_ignore_ascii_case(stripped) || (!folder.is_empty() && folder == trimmed);
        let wanted = if default { row["padrao"] == true } else { named };
        if wanted {
            return Ok(if row["padrao"] == true { DEFAULT_ID } else { folder }.to_owned());
        }
    }
    let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    if ids.is_empty() { return Err(format!("'{server}' não tem conta do Antigravity")); }
    Err(format!("conta '{trimmed}' não existe no Antigravity em '{server}' — lá há: {}", ids.join(", ")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn claude_is_found_by_folder_name_or_label() {
        let rows = json!([{"path": "C:\\Users\\r\\.claude", "label": "default"}, {"path": "C:\\Users\\r\\.claude-work", "label": "trabalho"}]);
        let find = |account: &str| pick(&rows, AgentProvider::Claude, account, "casa");
        for account in ["work", "trabalho", ".claude-work", "C:\\Users\\r\\.claude-work"] {
            assert_eq!(find(account).as_deref(), Ok("C:\\Users\\r\\.claude-work"), "{account}");
        }
        assert!(find("outra").unwrap_err().contains("trabalho"));
    }

    #[test]
    fn the_folder_wins_over_a_label_and_a_repeated_name_is_refused() {
        let rows = json!([{"path": "/r/.claude-a", "label": "work"}, {"path": "/r/.claude-work", "label": "b"}]);
        assert_eq!(pick(&rows, AgentProvider::Claude, "work", "casa").as_deref(), Ok("/r/.claude-work"));
        let twins = json!([{"path": "/r/.claude-a", "label": "time"}, {"path": "/r/.claude-b", "label": "time"}]);
        let error = pick(&twins, AgentProvider::Claude, "time", "casa").unwrap_err();
        assert!(error.contains("/r/.claude-a") && error.contains("/r/.claude-b"), "{error}");
        let folders = json!([{"path": "/d1/.claude-work", "label": "a"}, {"path": "/d2/.claude-work", "label": "b"}]);
        let error = pick(&folders, AgentProvider::Claude, "work", "casa").unwrap_err();
        assert!(error.contains("/d1/.claude-work") && error.contains("/d2/.claude-work"), "{error}");
        assert_eq!(pick(&folders, AgentProvider::Claude, "/d2/.claude-work", "casa").as_deref(), Ok("/d2/.claude-work"));
    }

    #[test]
    fn codex_goes_by_id_and_antigravity_keeps_the_default_explicit() {
        let codex = json!([{"id": "default", "name": "default"}, {"id": "work", "name": "Trabalho"}]);
        assert_eq!(pick(&codex, AgentProvider::Codex, "Trabalho", "casa").as_deref(), Ok("work"));
        assert!(pick(&codex, AgentProvider::Codex, "errada", "casa").is_err());
        let google = json!({"contas": [{"id": "default", "padrao": true, "pasta": "/r/.gemini"},
            {"id": "trabalho", "padrao": false, "pasta": "/r/.antigravity-trabalho"}]});
        let find = |account: &str| pick(&google, AgentProvider::Antigravity, account, "casa");
        for account in ["default", "/r/.gemini"] { assert_eq!(find(account).as_deref(), Ok("default"), "{account}"); }
        for account in ["trabalho", ".antigravity-trabalho", "/r/.antigravity-trabalho"] {
            assert_eq!(find(account).as_deref(), Ok("/r/.antigravity-trabalho"), "{account}");
        }
        assert!(pick(&json!({"contas": []}), AgentProvider::Antigravity, "default", "casa").is_err(), "sem a padrão lá, recusa antes do clone");
        let homonym = json!({"contas": [{"id": "padrao", "padrao": false, "pasta": "/r/.antigravity-padrao"}]});
        assert!(pick(&homonym, AgentProvider::Antigravity, "padrao", "casa").is_err(), "`padrao` é sempre a conta padrão, nunca a adicional com esse nome");
        let error = find("inexistente").unwrap_err();
        assert!(error.contains("default") && error.contains("trabalho"), "{error}");
    }
}
