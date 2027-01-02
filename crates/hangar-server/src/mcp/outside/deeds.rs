//! O que cada chamada de um app vira no histórico que a pessoa lê.
use hangar_outside_apps::Action;
use rmcp::model::{CallToolResult, JsonObject};
use serde_json::Value;

/// A ação e sobre o quê; `None`, o que não diz nada a quem lê (ajuda, catálogos, os próprios recados).
pub(super) fn of(tool: &str, raw: &JsonObject) -> Option<(Action, Option<String>)> {
    let text = |key: &str| raw.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
    Some(match tool {
        "sessions" | "machines" => (Action::Listed, None),
        "new_session" => (Action::Opened, text("nome")),
        "send" => (Action::Sent, text("alvo")),
        "group" => (Action::Sent, text("sessao")),
        "session_answer" => (Action::Answered, text("session")),
        "session_interrupt" => (Action::Stopped, text("session")),
        "close_session" => (Action::Closed, text("alvo")),
        "session_wait" => (Action::ReadSession, text("session")),
        "session_read" => (Action::ReadSession, text("alvo")),
        "fleet_search" => (Action::Searched, text("query")),
        "memory_search" => (Action::MemoryRead, text("query")),
        "memory_read" => (Action::MemoryRead, text("id")),
        "memory_save" => (Action::MemorySaved, text("title")),
        "memory_forget" => (Action::MemoryRemoved, text("id")),
        "scheduled_tasks" => match text("action").as_deref() {
            Some("list" | "deliveries") | None => return None,
            Some(_) => (Action::Scheduled, raw.get("task").and_then(|task| task["name"].as_str()).map(str::to_owned)),
        },
        "integration_call" => (Action::Integration, text("integration")),
        "remote_read" | "remote_list" | "remote_status" => (Action::Files, text("machine").zip(text("path")).map(|(machine, path)| format!("{machine}: {path}")).or_else(|| text("machine"))),
        "who_am_i" | "hangar_help" | "app_inbox" | "integration_wait" | "integrations_list" | "integration_tools" | "accounts" | "org_members" => return None,
        name => {
            if let Some(pinned) = name.strip_prefix("int__") { return Some((Action::Integration, pinned.split("__").next().map(str::to_owned))); }
            if name.starts_with("browser") || name == "visual_check" { return Some((Action::Browser, text("url"))); }
            if name.starts_with("whatsapp") { return Some((Action::Whatsapp, text("chat"))); }
            (Action::Other, Some(name.to_owned()))
        }
    })
}

/// A sessão aberta entra com o nome que ela ganhou, que pode não ser o pedido.
pub(super) fn target(asked: Option<String>, action: Action, result: &CallToolResult) -> Option<String> {
    let opened = result.structured_content.as_ref().filter(|_| action == Action::Opened).and_then(|out| out["target"].as_str());
    opened.map(str::to_owned).or(asked)
}

#[cfg(test)]
mod tests {
    use rmcp::model::ContentBlock;
    use serde_json::json;

    use super::*;

    fn said(tool: &str, raw: Value) -> Option<(Action, Option<String>)> { of(tool, raw.as_object().unwrap()) }

    #[test]
    fn each_call_says_what_was_done_and_never_the_message_itself() {
        assert_eq!(said("send", json!({"alvo": "api", "texto": "segredo"})), Some((Action::Sent, Some("api".into()))));
        assert_eq!(said("memory_save", json!({"title": "Preços", "body": "segredo"})), Some((Action::MemorySaved, Some("Preços".into()))));
        assert_eq!(said("int__gmail__send", json!({"body": "segredo"})), Some((Action::Integration, Some("gmail".into()))));
        assert_eq!(said("remote_read", json!({"machine": "vps", "path": "/a"})), Some((Action::Files, Some("vps: /a".into()))));
        assert_eq!(said("webhooks", json!({"action": "create"})), Some((Action::Other, Some("webhooks".into()))));
        assert_eq!(said("scheduled_tasks", json!({"action": "list"})), None);
        assert_eq!(said("hangar_help", json!({})), None);
    }

    #[test]
    fn a_session_enters_with_the_name_it_got() {
        let mut result = CallToolResult::success(vec![ContentBlock::text("ok")]);
        result.structured_content = Some(json!({"target": "vps::precos-2"}));
        assert_eq!(target(Some("precos".into()), Action::Opened, &result).as_deref(), Some("vps::precos-2"));
        assert_eq!(target(Some("precos".into()), Action::Sent, &result).as_deref(), Some("precos"));
    }
}
