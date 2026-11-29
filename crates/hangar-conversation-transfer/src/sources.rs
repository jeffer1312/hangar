//! Normalização das origens para o formato de histórico comum aos importadores.
use std::collections::HashMap;

use serde_json::{Value, json};

use crate::TransferError;

/// O formato da origem é independente do agente escolhido para continuar a conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceProvider {
    Claude,
    Antigravity,
}

/// Converte a origem inteira sem executar as ferramentas históricas.
///
/// # Errors
/// Recusa registros incompletos, JSON inválido e histórico sem mensagens.
pub fn normalize_source(
    provider: SourceProvider,
    raw: &[u8],
    session: &str,
    cwd: &str,
) -> Result<Vec<u8>, TransferError> {
    if provider == SourceProvider::Claude {
        return Ok(raw.to_vec());
    }
    if !raw.is_empty() && !raw.ends_with(b"\n") {
        return Err(TransferError::new("session_transfer_source_partial_line"));
    }
    let mut parser = hangar_transcript::AgyStream::for_transcript(None);
    let mut normalized = Vec::new();
    let mut parent = Value::Null;
    let mut last_step = None;
    for line in raw.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        let row: Value = serde_json::from_slice(line)
            .map_err(|_| TransferError::new("session_transfer_invalid_source_json"))?;
        let step = row["step_index"]
            .as_u64()
            .filter(|step| last_step.is_none_or(|last| *step > last))
            .ok_or_else(|| TransferError::new("session_transfer_invalid_source_schema"))?;
        if !row["type"].as_str().is_some_and(|kind| !kind.is_empty()) {
            return Err(TransferError::new("session_transfer_invalid_source_schema"));
        }
        for event in parser.feed(&row) {
            let (role, block, portable_role, portable_text) = match event.kind.as_str() {
                "user_msg" | "assistant_msg" => {
                    let role = if event.kind.as_str() == "user_msg" {
                        "user"
                    } else {
                        "assistant"
                    };
                    let text = event.text.clone().unwrap_or_default();
                    (
                        role,
                        json!({"type":"text","text":text}),
                        role,
                        Value::String(text),
                    )
                }
                "tool_use" => {
                    let name = event.tool_name.as_deref().unwrap_or("ferramenta");
                    let input = event.tool_input.clone().unwrap_or_default();
                    let command = (name == "Bash")
                        .then(|| input.get("command").and_then(Value::as_str))
                        .flatten();
                    let portable = command
                        .map(|command| json!(format!("Comando histórico: {command}")))
                        .unwrap_or(Value::Null);
                    (
                        "assistant",
                        json!({"type":"tool_use","id":event.tool_use_id,"name":name,"input":input}),
                        "assistant",
                        portable,
                    )
                }
                "tool_result" => {
                    let result = event.result.clone().unwrap_or_default();
                    (
                        "user",
                        json!({"type":"tool_result","tool_use_id":event.tool_use_id,"content":result,"is_error":event.is_error.unwrap_or(false)}),
                        "assistant",
                        json!(format!("Resultado histórico de ferramenta:\n{result}")),
                    )
                }
                _ => continue,
            };
            let uuid = crate::digest(format!("{session}:{}", event.id).as_bytes());
            let message = json!({"type":role,"uuid":uuid,"parentUuid":parent,"sessionId":session,"cwd":cwd,"portable_role":portable_role,"portable_text":portable_text,
                "timestamp":row["created_at"].as_str().unwrap_or("1970-01-01T00:00:00Z"),"message":{"role":role,"content":[block]}});
            serde_json::to_writer(&mut normalized, &message)?;
            normalized.push(b'\n');
            parent = message["uuid"].clone();
        }
        last_step = Some(step);
    }
    if normalized.is_empty() {
        return Err(TransferError::new("session_transfer_no_source_context"));
    }
    Ok(normalized)
}

/// Congela o histórico exibido após uma troca anterior, sem reaproveitar sua cópia injetada.
///
/// # Errors
/// Recusa registros inválidos ou uma origem sem mensagens.
pub fn compose_snapshot(rows: &[String]) -> Result<Vec<u8>, TransferError> {
    let mut messages: Vec<Value> = Vec::new();
    let mut positions = HashMap::new();
    for line in rows {
        let mut row: Value = serde_json::from_str(line)?;
        if row["isSidechain"] == true
            || row["isCompactSummary"] == true
            || row["type"] == "last-prompt"
        {
            continue;
        }
        let Some(uuid) = row["uuid"].as_str().map(str::to_owned) else {
            continue;
        };
        row.as_object_mut()
            .ok_or_else(|| TransferError::new("session_transfer_invalid_source_schema"))?
            .remove("logicalParentUuid");
        if let Some(index) = positions.get(&uuid).copied() {
            messages[index] = row;
        } else {
            positions.insert(uuid, messages.len());
            messages.push(row);
        }
    }
    if !messages
        .iter()
        .any(|row| matches!(row["type"].as_str(), Some("user" | "assistant")))
    {
        return Err(TransferError::new("session_transfer_no_source_context"));
    }
    let mut raw = Vec::new();
    let mut parent = Value::Null;
    for mut row in messages {
        // A seleção injetada ficou fora: seus pais são substituídos pela sequência exibida no Hangar.
        row["parentUuid"] = parent;
        parent = row["uuid"].clone();
        serde_json::to_writer(&mut raw, &row)?;
        raw.push(b'\n');
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_history_preserves_the_order_and_tools_as_history() {
        let raw = concat!(
            "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"Confira o relatório\",\"created_at\":\"2026-11-29T10:00:00Z\"}\n",
            "{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"content\":\"Vou conferir\",\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"command\":\"cat relatório.txt\"}}]}\n",
            "{\"step_index\":2,\"type\":\"RUN_COMMAND\",\"content\":\"Total: 42\",\"exit_code\":0}\n",
            "{\"step_index\":3,\"type\":\"FUTURE_RECORD\",\"extra\":{\"answer\":42}}\n",
            "{\"step_index\":4,\"type\":\"PLANNER_RESPONSE\",\"content\":\"O total é 42\"}\n"
        );
        let normalized = normalize_source(
            SourceProvider::Antigravity,
            raw.as_bytes(),
            "session",
            "/project",
        )
        .unwrap();
        let rows: Vec<Value> = normalized
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 5);
        assert_eq!(
            rows[0]["message"]["content"][0]["text"],
            "Confira o relatório"
        );
        assert_eq!(rows[1]["message"]["role"], "assistant");
        assert_eq!(rows[2]["message"]["content"][0]["type"], "tool_use");
        assert_eq!(
            rows[2]["message"]["content"][0]["input"]["command"],
            "cat relatório.txt"
        );
        assert_eq!(rows[3]["message"]["content"][0]["type"], "tool_result");
        assert_eq!(rows[3]["message"]["content"][0]["content"], "Total: 42");
        assert_eq!(rows[4]["parentUuid"], rows[3]["uuid"]);
        assert!(
            rows.iter()
                .all(|row| !row.to_string().contains("FUTURE_RECORD"))
        );
        assert_eq!(
            crate::convert_bytes(&normalized)
                .unwrap()
                .selected_uuids
                .len(),
            5
        );
    }
}
