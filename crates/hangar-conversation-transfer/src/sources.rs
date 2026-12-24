//! Normalização das origens para o formato de histórico comum aos importadores.
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use hangar_transcript::{AgyStream, LineParser, Provider};

use crate::TransferError;

/// O formato da origem é independente do agente escolhido para continuar a conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceProvider {
    Claude,
    Antigravity,
    Codex,
    Kimi,
    Pi,
    Omp,
    /// O espelho que o Hangar grava, no formato do Claude mas sem o encadeamento dele.
    OpenCode,
}

struct NormalizeState<'a> {
    session: &'a str,
    cwd: &'a str,
    normalized: Vec<u8>,
    parent: Value,
    seen_ids: HashSet<String>,
    sequence: usize,
}

struct EventFields<'a> {
    kind: &'a str,
    id: &'a str,
    text: Option<&'a str>,
    tool_name: Option<&'a str>,
    tool_use_id: Option<&'a str>,
    tool_input: Option<&'a Map<String, Value>>,
    result: Option<&'a str>,
    is_error: Option<bool>,
}

impl<'a> NormalizeState<'a> {
    fn new(session: &'a str, cwd: &'a str) -> Self {
        Self {
            session,
            cwd,
            normalized: Vec::new(),
            parent: Value::Null,
            seen_ids: HashSet::new(),
            sequence: 0,
        }
    }

    fn push_event(&mut self, event: EventFields<'_>, timestamp: &str) -> Result<(), TransferError> {
        let (role, block, portable_role, portable_text) = match event.kind {
            "user_msg" | "assistant_msg" => {
                let role = if event.kind == "user_msg" {
                    "user"
                } else {
                    "assistant"
                };
                let text = event.text.unwrap_or_default().to_owned();
                (
                    role,
                    json!({"type": "text", "text": text}),
                    role,
                    Value::String(text),
                )
            }
            "tool_use" => {
                let name = event.tool_name.unwrap_or("ferramenta");
                let input = event.tool_input.cloned().unwrap_or_default();
                let command = matches!(
                    name,
                    "Bash" | "Shell" | "shell" | "shell_command" | "exec_command"
                )
                .then(|| {
                    input
                        .get("command")
                        .or_else(|| input.get("cmd"))
                        .and_then(Value::as_str)
                })
                .flatten();
                let portable = command
                    .map(|command| json!(format!("Comando histórico: {command}")))
                    .unwrap_or(Value::Null);
                let tool_id = event
                    .tool_use_id
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("tool_{}", self.sequence));
                (
                    "assistant",
                    json!({"type": "tool_use", "id": tool_id, "name": name, "input": input}),
                    "assistant",
                    portable,
                )
            }
            "tool_result" => {
                let result = event.result.unwrap_or_default().to_owned();
                let tool_id = event
                    .tool_use_id
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("tool_res_{}", self.sequence));
                (
                    "user",
                    json!({
                        "type": "tool_result",
                        "tool_use_id": tool_id,
                        "content": result,
                        "is_error": event.is_error.unwrap_or(false)
                    }),
                    "assistant",
                    json!(format!("Resultado histórico de ferramenta:\n{result}")),
                )
            }
            _ => return Ok(()),
        };
        let key = if !event.id.is_empty() && self.seen_ids.insert(event.id.to_owned()) {
            format!("{}:{}", self.session, event.id)
        } else {
            format!("{}:{}:{}", self.session, event.id, self.sequence)
        };
        self.sequence += 1;
        let uuid = crate::digest(key.as_bytes());
        let message = json!({
            "type": role,
            "uuid": uuid,
            "parentUuid": self.parent,
            "sessionId": self.session,
            "cwd": self.cwd,
            "portable_role": portable_role,
            "portable_text": portable_text,
            "timestamp": timestamp,
            "message": {"role": role, "content": [block]}
        });
        serde_json::to_writer(&mut self.normalized, &message)?;
        self.normalized.push(b'\n');
        self.parent = message["uuid"].clone();
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, TransferError> {
        if self.normalized.is_empty() {
            return Err(TransferError::new("session_transfer_no_source_context"));
        }
        Ok(self.normalized)
    }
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
    match provider {
        SourceProvider::Claude => Ok(raw.to_vec()),
        SourceProvider::Antigravity => normalize_antigravity(raw, session, cwd),
        SourceProvider::Codex => normalize_transcript(Provider::Codex, raw, session, cwd),
        SourceProvider::Kimi => normalize_transcript(Provider::Kimi, raw, session, cwd),
        SourceProvider::Pi => normalize_transcript(Provider::Pi, raw, session, cwd),
        SourceProvider::Omp => normalize_transcript(Provider::Omp, raw, session, cwd),
        SourceProvider::OpenCode => normalize_transcript(Provider::OpenCode, raw, session, cwd),
    }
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
        // Pais refeitos sem a cópia injetada.
        row["parentUuid"] = parent;
        parent = row["uuid"].clone();
        serde_json::to_writer(&mut raw, &row)?;
        raw.push(b'\n');
    }
    Ok(raw)
}

fn normalize_antigravity(raw: &[u8], session: &str, cwd: &str) -> Result<Vec<u8>, TransferError> {
    if !raw.is_empty() && !raw.ends_with(b"\n") {
        return Err(TransferError::new("session_transfer_source_partial_line"));
    }
    let mut parser = AgyStream::for_transcript(None);
    let mut state = NormalizeState::new(session, cwd);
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
        let timestamp = row["created_at"].as_str().unwrap_or("1970-01-01T00:00:00Z");
        for event in parser.feed(&row) {
            state.push_event(
                EventFields {
                    kind: event.kind.as_str(),
                    id: event.id.as_str(),
                    text: event.text.as_deref(),
                    tool_name: event.tool_name.as_deref(),
                    tool_use_id: event.tool_use_id.as_deref(),
                    tool_input: event.tool_input.as_ref(),
                    result: event.result.as_deref(),
                    is_error: event.is_error,
                },
                timestamp,
            )?;
        }
        last_step = Some(step);
    }
    state.finish()
}

fn normalize_transcript(
    provider: Provider,
    raw: &[u8],
    session: &str,
    cwd: &str,
) -> Result<Vec<u8>, TransferError> {
    if !raw.is_empty() && !raw.ends_with(b"\n") {
        return Err(TransferError::new("session_transfer_source_partial_line"));
    }
    let mut parser = LineParser::new(provider);
    let mut state = NormalizeState::new(session, cwd);
    let mut offset = 0usize;
    let mut last = Value::Null;
    // Macro porque o tipo do evento é do hangar-api, que este crate não importa.
    macro_rules! push {
        ($row:expr, $event:expr) => {{
            let event = $event;
            state.push_event(
                EventFields {
                    kind: event.kind.as_str(),
                    id: event.id.as_str(),
                    text: event.text.as_deref(),
                    tool_name: event.tool_name.as_deref(),
                    tool_use_id: event.tool_use_id.as_deref(),
                    tool_input: event.tool_input.as_ref(),
                    result: event.result.as_deref(),
                    is_error: event.is_error,
                },
                &resolve_timestamp($row, event.ts),
            )?;
        }};
    }
    for line in raw.split_inclusive(|b| *b == b'\n') {
        let trimmed = line.strip_suffix(b"\n").unwrap_or(line);
        let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
        if !trimmed.is_empty() {
            let row: Value = serde_json::from_slice(trimmed)
                .map_err(|_| TransferError::new("session_transfer_invalid_source_json"))?;
            if !row.is_object() {
                return Err(TransferError::new("session_transfer_invalid_source_schema"));
            }
            for event in parser.feed(trimmed, offset as u64) {
                push!(&row, event);
            }
            last = row;
        }
        offset += line.len();
    }
    // O Pi segura a mensagem do usuário até a linha seguinte: o último pedido só sai aqui.
    for event in parser.flush() {
        push!(&last, event);
    }
    state.finish()
}

fn resolve_timestamp(row: &Value, event_ts: Option<f64>) -> String {
    if let Some(text) = row["timestamp"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| row["created_at"].as_str().filter(|s| !s.is_empty()))
    {
        return text.to_owned();
    }
    let seconds = event_ts
        .filter(|ts| ts.is_finite() && *ts > 0.0)
        .or_else(|| {
            row["time"]
                .as_f64()
                .filter(|ms| ms.is_finite() && *ms > 0.0)
                .map(|ms| ms / 1000.0)
        });
    seconds
        .and_then(|ts| format_unix_secs_utc(ts.trunc() as i64))
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

fn format_unix_secs_utc(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    // Conversão civil UTC (algoritmo de Hinnant) a partir da época Unix (1970-01-01).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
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

    #[test]
    fn codex_history_preserves_messages_and_tools_as_history() {
        let raw = concat!(
            "{\"timestamp\":\"2026-12-01T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"thr-1\"}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"<environment_context>cwd=/project</environment_context>\"}]}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Confira o relatório\"}]}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:03Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"reasoning\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"pensando\"}]}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:04Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Vou conferir\"}]}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:05Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"exec_command\",\"arguments\":\"{\\\"cmd\\\":\\\"cat relatório.txt\\\"}\"}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:06Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"function_call_output\",\"call_id\":\"call_1\",\"output\":\"Total: 42\"}}\n",
            "{\"timestamp\":\"2026-12-01T10:00:07Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"O total é 42\"}]}}\n"
        );
        let normalized = normalize_source(
            SourceProvider::Codex,
            raw.as_bytes(),
            "thr-1",
            "/project",
        )
        .expect("histórico Codex válido deve normalizar");
        let rows: Vec<Value> = normalized
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).expect("linha JSONL normalizada"))
            .collect();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0]["type"], "user");
        assert_eq!(
            rows[0]["message"]["content"][0]["text"],
            "Confira o relatório"
        );
        assert_eq!(rows[0]["timestamp"], "2026-12-01T10:00:02Z");
        assert_eq!(rows[1]["type"], "assistant");
        assert_eq!(rows[1]["message"]["content"][0]["text"], "Vou conferir");
        assert_eq!(rows[2]["message"]["content"][0]["type"], "tool_use");
        assert_eq!(rows[2]["message"]["content"][0]["name"], "exec_command");
        assert_eq!(rows[2]["message"]["content"][0]["id"], "call_1");
        assert_eq!(rows[3]["message"]["content"][0]["type"], "tool_result");
        assert_eq!(rows[3]["message"]["content"][0]["tool_use_id"], "call_1");
        assert_eq!(rows[3]["message"]["content"][0]["content"], "Total: 42");
        assert_eq!(rows[4]["message"]["content"][0]["text"], "O total é 42");
        assert_eq!(rows[4]["parentUuid"], rows[3]["uuid"]);
        assert!(rows.iter().all(|row| !row.to_string().contains("pensando")));
        assert!(
            rows.iter()
                .all(|row| !row.to_string().contains("environment_context"))
        );
        assert_eq!(
            crate::convert_bytes(&normalized)
                .expect("JSONL normalizado deve ser aceito por convert_bytes")
                .selected_uuids
                .len(),
            5
        );
    }

    #[test]
    fn kimi_history_preserves_messages_and_tools_as_history() {
        let raw = concat!(
            "{\"time\":1764583200000,\"type\":\"context.append_message\",\"message\":{\"id\":\"u1\",\"role\":\"user\",\"origin\":{\"kind\":\"user\"},\"content\":[{\"type\":\"text\",\"text\":\"Confira o relatório\"}]}}\n",
            "{\"time\":1764583201000,\"type\":\"context.append_loop_event\",\"event\":{\"uuid\":\"th1\",\"type\":\"content.part\",\"part\":{\"type\":\"think\",\"think\":\"raciocínio interno\"}}}\n",
            "{\"time\":1764583202000,\"type\":\"context.append_loop_event\",\"event\":{\"uuid\":\"a1\",\"type\":\"content.part\",\"part\":{\"type\":\"text\",\"text\":\"Vou conferir\"}}}\n",
            "{\"time\":1764583203000,\"type\":\"context.append_loop_event\",\"event\":{\"uuid\":\"tc1\",\"type\":\"tool.call\",\"toolCallId\":\"call_k1\",\"name\":\"Shell\",\"args\":{\"command\":\"cat relatório.txt\"}}}\n",
            "{\"time\":1764583204000,\"type\":\"context.append_loop_event\",\"event\":{\"uuid\":\"tr1\",\"type\":\"tool.result\",\"toolCallId\":\"call_k1\",\"result\":{\"output\":\"Total: 42\",\"isError\":false}}}\n",
            "{\"time\":1764583205000,\"type\":\"context.append_loop_event\",\"event\":{\"uuid\":\"a2\",\"type\":\"content.part\",\"part\":{\"type\":\"text\",\"text\":\"O total é 42\"}}}\n"
        );
        let normalized = normalize_source(
            SourceProvider::Kimi,
            raw.as_bytes(),
            "kimi-1",
            "/project",
        )
        .expect("histórico Kimi válido deve normalizar");
        let rows: Vec<Value> = normalized
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).expect("linha JSONL normalizada"))
            .collect();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0]["timestamp"], "2025-12-01T10:00:00Z");
        assert_eq!(rows[1]["timestamp"], "2025-12-01T10:00:02Z");
        assert_eq!(rows[4]["timestamp"], "2025-12-01T10:00:05Z");
        assert_eq!(
            rows[0]["message"]["content"][0]["text"],
            "Confira o relatório"
        );
        assert_eq!(rows[1]["message"]["content"][0]["text"], "Vou conferir");
        assert_eq!(rows[2]["message"]["content"][0]["type"], "tool_use");
        assert_eq!(rows[2]["message"]["content"][0]["id"], "call_k1");
        assert_eq!(rows[3]["message"]["content"][0]["type"], "tool_result");
        assert_eq!(rows[3]["message"]["content"][0]["tool_use_id"], "call_k1");
        assert_eq!(rows[3]["message"]["content"][0]["content"], "Total: 42");
        assert_eq!(rows[4]["message"]["content"][0]["text"], "O total é 42");
        assert_eq!(rows[4]["parentUuid"], rows[3]["uuid"]);
        assert!(
            rows.iter()
                .all(|row| !row.to_string().contains("raciocínio interno"))
        );
        assert_eq!(
            crate::convert_bytes(&normalized)
                .expect("JSONL normalizado deve ser aceito por convert_bytes")
                .selected_uuids
                .len(),
            5
        );
    }

    #[test]
    fn codex_and_kimi_reject_partial_line_invalid_json_and_empty_history() {
        for provider in [SourceProvider::Codex, SourceProvider::Kimi] {
            assert_eq!(
                normalize_source(provider, b"{\"type\":\"x\"}", "s", "/p")
                    .unwrap_err()
                    .code,
                "session_transfer_source_partial_line"
            );
            assert_eq!(
                normalize_source(provider, b"{broken}\n", "s", "/p")
                    .unwrap_err()
                    .code,
                "session_transfer_invalid_source_json"
            );
            assert_eq!(
                normalize_source(provider, b"[]\n", "s", "/p")
                    .unwrap_err()
                    .code,
                "session_transfer_invalid_source_schema"
            );
            assert_eq!(
                normalize_source(provider, b"{\"type\":\"session_meta\"}\n", "s", "/p")
                    .unwrap_err()
                    .code,
                "session_transfer_no_source_context"
            );
        }
    }

    #[test]
    fn the_opencode_mirror_becomes_a_chain_without_thinking_or_compaction_summary() {
        let raw = concat!(
            "{\"type\":\"user\",\"uuid\":\"msg_1\",\"timestamp\":\"2026-01-01T00:00:01.000Z\",\"sessionId\":\"ses_a1\",\"cwd\":\"/w\",\"message\":{\"role\":\"user\",\"content\":\"Confira o relatório\"}}\n",
            "{\"type\":\"assistant\",\"uuid\":\"msg_2:0\",\"timestamp\":\"2026-01-01T00:00:02.000Z\",\"message\":{\"id\":\"msg_2\",\"role\":\"assistant\",\"content\":[{\"type\":\"thinking\",\"thinking\":\"raciocínio interno\"}]}}\n",
            "{\"type\":\"assistant\",\"uuid\":\"msg_2:1\",\"timestamp\":\"2026-01-01T00:00:03.000Z\",\"message\":{\"id\":\"msg_2\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"O total é 42\"}]}}\n",
            "{\"type\":\"user\",\"uuid\":\"msg_3:0\",\"timestamp\":\"2026-01-01T00:00:04.000Z\",\"isCompactSummary\":true,\"message\":{\"role\":\"user\",\"content\":\"resumo da compactação\"}}\n",
        );
        assert!(crate::convert_bytes(raw.as_bytes()).is_err(), "o espelho cru não tem encadeamento");
        let normalized = normalize_source(SourceProvider::OpenCode, raw.as_bytes(), "ses_a1", "/w").unwrap();
        let rows: Vec<Value> = normalized.split(|b| *b == b'\n').filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap()).collect();
        assert_eq!(rows.iter().map(|row| row["portable_text"].as_str().unwrap()).collect::<Vec<_>>(), ["Confira o relatório", "O total é 42"]);
        assert_eq!(rows[1]["parentUuid"], rows[0]["uuid"]);
        assert_eq!(crate::convert_bytes(&normalized).unwrap().selected_uuids.len(), 2);
    }

    /// Formato real do Pi (o omp grava o mesmo), anonimizado.
    #[test]
    fn pi_and_omp_history_keeps_the_text_in_order_up_to_the_last_request() {
        let raw = concat!(
            "{\"type\":\"session\",\"version\":3,\"id\":\"s1\",\"timestamp\":\"2026-01-01T00:00:00.000Z\",\"cwd\":\"/work/demo\"}\n",
            "{\"type\":\"model_change\",\"id\":\"mc1\",\"parentId\":\"s1\",\"timestamp\":\"2026-01-01T00:00:01.000Z\",\"provider\":\"demo-provider\",\"modelId\":\"demo-model-1\"}\n",
            "{\"type\":\"message\",\"id\":\"n1\",\"parentId\":\"mc1\",\"timestamp\":\"2026-01-01T00:00:02.000Z\",\"message\":{\"role\":\"user\",\"timestamp\":1767225602000,\"content\":[{\"type\":\"text\",\"text\":\"Confira o relatório\"}]}}\n",
            "{\"type\":\"message\",\"id\":\"n2\",\"parentId\":\"n1\",\"timestamp\":\"2026-01-01T00:00:03.000Z\",\"message\":{\"role\":\"assistant\",\"timestamp\":1767225603000,\"content\":[{\"type\":\"thinking\",\"thinking\":\"raciocínio interno\"},{\"type\":\"text\",\"text\":\"Vou conferir\"},{\"type\":\"toolCall\",\"id\":\"call_1\",\"name\":\"bash\",\"arguments\":{\"command\":\"cat relatório.txt\"}}]}}\n",
            "{\"type\":\"message\",\"id\":\"n3\",\"parentId\":\"n2\",\"timestamp\":\"2026-01-01T00:00:04.000Z\",\"message\":{\"role\":\"toolResult\",\"toolCallId\":\"call_1\",\"toolName\":\"bash\",\"isError\":false,\"content\":[{\"type\":\"text\",\"text\":\"Total: 42\"}]}}\n",
            "{\"type\":\"message\",\"id\":\"n4\",\"parentId\":\"n3\",\"timestamp\":\"2026-01-01T00:00:05.000Z\",\"message\":{\"role\":\"assistant\",\"timestamp\":1767225605000,\"content\":[{\"type\":\"text\",\"text\":\"O total é 42\"}]}}\n",
            "{\"type\":\"message\",\"id\":\"n5\",\"parentId\":\"n4\",\"timestamp\":\"2026-01-01T00:00:06.000Z\",\"message\":{\"role\":\"user\",\"timestamp\":1767225606000,\"content\":[{\"type\":\"text\",\"text\":\"Agora some 8\"}]}}\n"
        );
        for provider in [SourceProvider::Pi, SourceProvider::Omp] {
            let normalized = normalize_source(provider, raw.as_bytes(), "pi-1", "/project")
                .expect("histórico Pi válido deve normalizar");
            let rows: Vec<Value> = normalized
                .split(|b| *b == b'\n')
                .filter(|line| !line.is_empty())
                .map(|line| serde_json::from_slice(line).expect("linha JSONL normalizada"))
                .collect();
            assert_eq!(rows.len(), 6, "{provider:?}: o último pedido, sem resposta ainda, também vai");
            assert_eq!(rows[0]["message"]["content"][0]["text"], "Confira o relatório");
            assert_eq!(rows[1]["message"]["content"][0]["text"], "Vou conferir");
            assert_eq!(rows[2]["message"]["content"][0]["type"], "tool_use");
            assert_eq!(rows[3]["message"]["content"][0]["content"], "Total: 42");
            assert_eq!(rows[4]["message"]["content"][0]["text"], "O total é 42");
            assert_eq!(rows[5]["type"], "user");
            assert_eq!(rows[5]["message"]["content"][0]["text"], "Agora some 8");
            assert_eq!(rows[5]["parentUuid"], rows[4]["uuid"]);
            assert!(rows.iter().all(|row| !row.to_string().contains("raciocínio interno")));
            let header = crate::DossierHeader { cwd: "/project".into(), source_provider: "pi".into(), ..Default::default() };
            let dossier = crate::portable_dossier(&normalized, &header, crate::DEFAULT_HISTORY_BUDGET).unwrap();
            assert!(dossier.items.iter().any(|item| item.to_string().contains("Agora some 8")));
        }
    }
}
