//! A CLI do Claude pode juntar entradas independentes. Os outros agentes dividem uma em vários blocos.

use hangar_api::chat::ChatKind;
use serde_json::Value;

use crate::Provider;

#[derive(Debug, PartialEq)]
pub struct TerminalInput {
    pub id: String,
    pub text: String,
    pub steer: bool,
    pub commit_blocks: Option<Vec<String>>,
}

pub fn terminal_input(provider: Provider, conversation: &str, value: &Value) -> Option<TerminalInput> {
    if conversation.is_empty() { return None; }
    let (mut events, id, steer) = match provider {
        Provider::Claude => {
            if value["sessionId"] != conversation || value["isSidechain"] == true || value["isMeta"] == true
                || value["isCompactSummary"] == true || value["origin"]["kind"] == "peer" { return None; }
            let steer = match value["type"].as_str()? {
                "user" if !value["uuid"].as_str()?.is_empty() => false,
                "queue-operation" if value["operation"] == "remove" && !value["deliveryId"].as_str()?.is_empty() => true,
                "attachment" if value["attachment"]["type"] == "queued_command"
                    && !value["attachment"]["delivery_id"].as_str()?.is_empty() => true,
                _ => return None,
            };
            (crate::claude::parse_obj(value.as_object()?, |_| None), None, steer)
        }
        Provider::Codex => {
            let params = &value["params"];
            let item = &params["item"];
            if value["method"] != "item/completed" || params["threadId"] != conversation
                || item["type"] != "userMessage" { return None; }
            let id = item["id"].as_str()?.to_owned();
            let text = input_text(&item["content"])?;
            return (!id.is_empty() && !crate::is_context_wrapper(&text)).then_some(TerminalInput { id, text, steer: false, commit_blocks: None });
        }
        Provider::Pi | Provider::Omp if value["message"]["role"] == "user" => {
            (crate::parse_pi_object(value), Some(value["id"].as_str()?), false)
        }
        Provider::Kimi if value["type"] == "context.append_message" => {
            (crate::parse_kimi_object(value), Some(value["message"]["id"].as_str()?), false)
        }
        Provider::Antigravity if value["type"] == "USER_INPUT" && value["source"] == "USER_EXPLICIT" => {
            (crate::AgyStream::for_transcript(None).feed(value), None, false)
        }
        _ => return None,
    };
    let id = id.unwrap_or(&events.first()?.id).to_owned();
    let commit_blocks = if provider == Provider::Claude {
        events.iter_mut().find_map(|event| event.commit_blocks.take())
    } else { None };
    let text = events.into_iter().filter(|e| e.kind == ChatKind::UserMsg)
        .filter_map(|e| e.text).collect::<Vec<_>>().join("\n");
    let text = if provider == Provider::Antigravity {
        text.strip_prefix("/plan ").unwrap_or(&text)
    } else { &text };
    (!id.is_empty() && !text.trim().is_empty() && (commit_blocks.is_some() || !text.trim_start().starts_with('/')))
        .then(|| TerminalInput { id, text: text.to_owned(), steer, commit_blocks })
}

/// O mesmo texto sai no pedido e nos blocos concluídos do Codex.
pub fn input_text(blocks: &Value) -> Option<String> {
    let text: String = blocks.as_array()?.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn message_source_terminal_claude() {
        let parse = |row| terminal_input(Provider::Claude, "c", &row);
        let row = json!({"type":"user","uuid":"id","sessionId":"c","message":{"content":"[de: eu] teste"}});
        assert_eq!(parse(row.clone()).unwrap().text, "[de: eu] teste");
        for (key, value) in [("isMeta", json!(true)), ("isSidechain", json!(true)), ("isCompactSummary", json!(true)), ("sessionId", json!("outra")),
            ("message", json!({"content":[{"type":"tool_result","content":"resultado"}]})),
            ("message", json!({"content":"<command-name>/clear</command-name>"}))] {
            let mut invalid = row.clone();
            invalid[key] = value;
            assert_eq!(parse(invalid), None);
        }
        let remove = parse(json!({"type":"queue-operation","operation":"remove","sessionId":"c","deliveryId":"d","content":"oi"})).unwrap();
        let attachment = parse(json!({"type":"attachment","sessionId":"c","attachment":{"type":"queued_command","delivery_id":"d","prompt":[{"type":"text","text":"oi"}]}})).unwrap();
        assert_eq!(remove, attachment);
        assert!(remove.steer);
    }

    #[test]
    fn message_source_terminal_claude_merges_cleaned_entries_only() {
        let row = json!({"type":"user","uuid":"id","sessionId":"c","message":{"content":[
            {"type":"text","text":"primeiro\npedido"},
            {"type":"text","text":"<system-reminder>ignorar</system-reminder>"},
            {"type":"text","text":"segundo"}
        ]}});
        let input = terminal_input(Provider::Claude, "c", &row).unwrap();
        assert_eq!(input.commit_blocks.unwrap(), ["primeiro\npedido", "segundo"]);
    }

    #[test]
    fn message_source_terminal_codex() {
        let parse = |row| terminal_input(Provider::Codex, "c", &row);
        let row = json!({"method":"item/completed","params":{"threadId":"c","item":{"type":"userMessage","id":"item","content":[{"type":"text","text":"oi"}]}}});
        assert_eq!(parse(row.clone()).unwrap().id, "item");
        let mut invalid = row.clone();
        invalid["params"]["threadId"] = json!("filha");
        assert_eq!(parse(invalid), None);
        let mut invalid = row;
        invalid["method"] = json!("item/started");
        assert_eq!(parse(invalid), None);
        assert_eq!(parse(json!({"type":"event_msg","payload":{"type":"user_message","message":"oi"}})), None);
    }

    #[test]
    fn message_source_terminal_other_agents() {
        let message = json!({"id":"u","origin":{"kind":"user"},"role":"user","content":[{"type":"text","text":"a"},{"type":"text","text":"b"}]});
        for provider in [Provider::Pi, Provider::Omp] {
            assert_eq!(terminal_input(provider, "c", &json!({"type":"message","id":"p","message":message})).unwrap().text, "a\nb");
            assert_eq!(terminal_input(provider, "c", &json!({"type":"custom_message","customType":"claude-hook-context","content":"oi"})), None);
        }
        let mut row = json!({"type":"context.append_message","message":message});
        assert_eq!(terminal_input(Provider::Kimi, "c", &row).unwrap().text, "a\nb");
        row["message"]["origin"]["kind"] = json!("system");
        assert_eq!(terminal_input(Provider::Kimi, "c", &row), None);
        let mut row = json!({"type":"USER_INPUT","step_index":5,"source":"USER_EXPLICIT","content":"<USER_REQUEST>oi</USER_REQUEST>"});
        assert_eq!(terminal_input(Provider::Antigravity, "c", &row).unwrap().id, "agy:5");
        row["type"] = json!("SUBAGENT_REPORT");
        assert_eq!(terminal_input(Provider::Antigravity, "c", &row), None);
    }
}
