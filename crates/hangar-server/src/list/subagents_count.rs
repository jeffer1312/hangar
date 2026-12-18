//! Subagentes rodando de cada sessão, para a linha da lista do dono. Só fontes em memória: a vista do ator
//! (Claude sem terminal e Codex) e os avisos do plugin (Claude com terminal). Pi, omp, Kimi e Antigravity
//! ficam sem o campo: o deles só sai dos arquivos de cada subagente, caro demais a cada tique.
use std::collections::{BTreeMap, HashMap};

use hangar_api::session::SessionRow;
use serde_json::Value;

use crate::plugin::{AgentLife, AgentState};

/// Subagentes rodando segundo o plugin, por nome de sessão.
pub(crate) type PluginLives = HashMap<String, HashMap<String, AgentLife>>;

/// `headless`: retrato do runtime por nome (`headless_by_name`).
pub(crate) fn fill(rows: &mut [SessionRow], headless: Option<&BTreeMap<String, Value>>, plugin: &PluginLives) {
    for row in rows.iter_mut() {
        let (count, since) = running(row, headless.and_then(|all| all.get(&row.name)), plugin.get(&row.name));
        row.subagents_running = count;
        row.subagents_since = since;
    }
}

fn running(row: &SessionRow, snapshot: Option<&Value>, plugin: Option<&HashMap<String, AgentLife>>) -> (u32, Option<f64>) {
    // Sessão morta não tem subagente vivo, mesmo que o fim dele nunca tenha chegado.
    if row.state == "dead" { return (0, None); }
    let mut lives = plugin.cloned().unwrap_or_default();
    // A mesma junção da rota `/subagents`. Conta a vista do ator (`subagent_states`), não o `codex_subagents` do
    // estado público: esse é o recorte que os aparelhos veem, só da conversa atual e sem estado quando não dá para enviar.
    let resumed_at = snapshot.map(|s| crate::subagents::merge_lives(&mut lives, &s["view"]["subagent_states"])).unwrap_or_default();
    let running: Vec<_> = lives.iter().filter(|(_, life)| life.state == AgentState::Running).collect();
    let count = u32::try_from(running.len()).unwrap_or(u32::MAX);
    let started = |(id, life): &(&String, &AgentLife)| life.since.as_ref().or_else(|| resumed_at.get(*id))
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).map(|at| at.timestamp_millis() as f64 / 1000.);
    // Sem o começo de algum deles, o mais antigo é desconhecido.
    let since = running.iter().map(started).collect::<Option<Vec<f64>>>().and_then(|all| all.into_iter().reduce(f64::min));
    (count, since)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(state: &str) -> SessionRow { serde_json::from_value(json!({"name": "s", "provider": "claude", "state": state})).unwrap() }
    fn life(state: AgentState, since: Option<&str>) -> AgentLife { AgentLife { state, ended_at: None, since: since.map(str::to_owned) } }

    #[test]
    fn counts_the_running_ones_and_the_oldest_start() {
        let lives = HashMap::from([("a".to_owned(), life(AgentState::Running, Some("1970-01-01T00:00:20.000Z"))),
            ("b".to_owned(), life(AgentState::Running, Some("1970-01-01T00:00:10.000Z"))),
            ("c".to_owned(), life(AgentState::Finished, None))]);
        assert_eq!(running(&row("idle"), None, Some(&lives)), (2, Some(10.)));
        assert_eq!(running(&row("dead"), None, Some(&lives)), (0, None), "morta não conta");
    }

    #[test]
    fn the_actor_wins_id_by_id_and_keeps_the_plugin_start() {
        let lives = HashMap::from([("a".to_owned(), life(AgentState::Running, Some("1970-01-01T00:00:20.000Z"))),
            ("b".to_owned(), life(AgentState::Running, Some("1970-01-01T00:00:30.000Z"))),
            ("p".to_owned(), life(AgentState::Running, Some("1970-01-01T00:00:40.000Z")))]);
        let snapshot = json!({"view": {"subagent_states": {"a": {"state": "completed"}, "b": {"state": "running"}}}});
        assert_eq!(running(&row("working"), Some(&snapshot), Some(&lives)), (2, Some(30.)), "b guarda o começo do plugin");
        let unknown = json!({"view": {"subagent_states": {"x": {"state": "running"}}}});
        assert_eq!(running(&row("working"), Some(&unknown), None), (1, None), "sem o começo de x");
        let mut rows = vec![row("idle")];
        fill(&mut rows, None, &PluginLives::new());
        assert_eq!((rows[0].subagents_running, rows[0].subagents_since), (0, None));
        assert!(serde_json::to_value(&rows[0]).unwrap().get("subagents_running").is_none(), "zero não vai ao JSON");
    }
}
