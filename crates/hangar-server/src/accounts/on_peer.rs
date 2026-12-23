//! A conta pedida para outra máquina, procurada na lista de contas de lá.
use reqwest::Method;
use serde_json::Value;

use super::antigravity::DEFAULT_ID;
use crate::groups::peers::{PeerClient, PeerError};
use crate::session_open::AgentProvider;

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
    let answer = peers.call(server, Method::GET, path, None).await.map_err(NotFound::Unread)?.unwrap_or(Value::Null);
    pick(&answer, provider, account, server).map_err(NotFound::Unknown)
}

pub(crate) fn pick(answer: &Value, provider: AgentProvider, account: &str, server: &str) -> Result<String, String> {
    let list = if provider == AgentProvider::Antigravity { &answer["contas"] } else { answer };
    let rows = list.as_array().map(Vec::as_slice).unwrap_or_default();
    match provider {
        AgentProvider::Antigravity => antigravity(rows, account, server),
        AgentProvider::Codex => by_id_or_name(rows, ("id", "name"), account, server),
        _ => by_id_or_name(rows, ("path", "label"), account, server),
    }
}

/// O identificador exato vence, depois o nome da pasta (`work` acha `.claude-work`), depois o rótulo, que só vale sozinho:
/// escolher entre duas gastaria a cota da conta errada sem dizer.
fn by_id_or_name(rows: &[Value], (id, label): (&str, &str), account: &str, server: &str) -> Result<String, String> {
    let ids = || rows.iter().filter_map(|row| row[id].as_str());
    let in_folder = |path: &str| {
        let folder = path.rsplit(['/', '\\']).next().unwrap_or_default();
        folder == account || folder.strip_prefix(".claude-") == Some(account)
    };
    if let Some(found) = ids().find(|value| *value == account).or_else(|| ids().find(|value| in_folder(value))) {
        return Ok(found.to_owned());
    }
    let labeled: Vec<&str> = rows.iter().filter(|row| row[label] == account).filter_map(|row| row[id].as_str()).collect();
    match labeled.as_slice() {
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
    if is_antigravity_default(trimmed) { return Ok(DEFAULT_ID.to_owned()); }
    let stripped = trimmed.strip_prefix(hangar_antigravity::paths::ACCOUNT_PREFIX).unwrap_or(trimmed);
    for row in rows {
        let (id, folder) = (row["id"].as_str().unwrap_or_default(), row["pasta"].as_str().unwrap_or_default());
        if id.eq_ignore_ascii_case(trimmed) || id.eq_ignore_ascii_case(stripped) || (!folder.is_empty() && folder == trimmed) {
            return Ok(if row["padrao"] == true { DEFAULT_ID } else { folder }.to_owned());
        }
    }
    let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    let there = if ids.is_empty() { DEFAULT_ID.to_owned() } else { ids.join(", ") };
    Err(format!("conta '{trimmed}' não existe no Antigravity em '{server}' — lá há: {there}"))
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
    fn the_folder_wins_over_a_label_and_a_repeated_label_is_refused() {
        let rows = json!([{"path": "/r/.claude-a", "label": "work"}, {"path": "/r/.claude-work", "label": "b"}]);
        assert_eq!(pick(&rows, AgentProvider::Claude, "work", "casa").as_deref(), Ok("/r/.claude-work"));
        let twins = json!([{"path": "/r/.claude-a", "label": "time"}, {"path": "/r/.claude-b", "label": "time"}]);
        let error = pick(&twins, AgentProvider::Claude, "time", "casa").unwrap_err();
        assert!(error.contains("/r/.claude-a") && error.contains("/r/.claude-b"), "{error}");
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
        let error = find("inexistente").unwrap_err();
        assert!(error.contains("default") && error.contains("trabalho"), "{error}");
    }
}
