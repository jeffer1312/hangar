//! O ciclo de vida dos subagentes que o ator leu, casado com o aviso do plugin.
use std::collections::HashMap;

use serde_json::Value;

use crate::plugin::{AgentLife, AgentState};

/// `{"<agentId>": {"state": running|completed|failed|stopped, "start_time": ms, "end_time": ms|null}}` do ator; o começo
/// só o OpenCode diz.
pub fn headless_lives(map: &Value) -> HashMap<String, AgentLife> {
    map.as_object().into_iter().flatten().filter_map(|(id, v)| {
        let state = match v.get("state").and_then(Value::as_str)? {
            "running" => AgentState::Running,
            "completed" => AgentState::Finished,
            "failed" | "stopped" => AgentState::Failed,
            _ => return None,
        };
        let at = |name: &str| v.get(name).and_then(Value::as_i64)
            .and_then(chrono::DateTime::from_timestamp_millis).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        Some((id.clone(), AgentLife { state, ended_at: at("end_time"), since: at("start_time") }))
    }).collect()
}

/// O ciclo que o ator leu (`runtime`, no formato de `headless_lives`) vence o aviso do plugin, id por id. Devolve o
/// começo que o plugin tinha para cada Running que o ator relê sem começo.
pub fn merge_lives(lives: &mut HashMap<String, AgentLife>, runtime: &Value) -> HashMap<String, String> {
    let mut resumed_at = HashMap::new();
    for (id, life) in headless_lives(runtime) {
        if life.state == AgentState::Running && life.since.is_none()
            && let Some(since) = lives.get(&id).and_then(|previous| previous.since.clone()) {
            resumed_at.insert(id.clone(), since);
        }
        lives.insert(id, life);
    }
    resumed_at
}
