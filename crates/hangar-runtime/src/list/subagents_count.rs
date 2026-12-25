//! Subagentes rodando de cada sessão, para a linha da lista do dono. Só fontes em memória: a vista do ator
//! (Claude sem terminal, Codex e OpenCode) e os avisos do plugin (Claude com terminal). Pi, omp, Kimi e Antigravity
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

/// Rodada parcial: o retrato do runtime ainda é o da última rodada inteira, então a linha contada por ele (sem terminal
/// e todo Codex) guarda o que a anterior (`previous`) tinha, já cortada pelo mesmo retrato, e só as com plugin são
/// recontadas. Morta segue sem nenhum.
pub(crate) fn fill_partial(rows: &mut [SessionRow], previous: &[SessionRow], plugin: &PluginLives) {
    for row in rows.iter_mut() {
        let (count, since) = match previous.iter().find(|p| p.name == row.name).filter(|_| super::facts::from_runtime(row)) {
            Some(_) if row.state == "dead" => (0, None),
            Some(kept) => (kept.subagents_running, kept.subagents_since),
            None => running(row, None, plugin.get(&row.name)),
        };
        row.subagents_running = count;
        row.subagents_since = since;
    }
}

/// `{id: {"state"}}` de cada subagente da vista do ator, com o estado cru e o começo de quem o diz. O Codex já manda o recorte pronto
/// (`subagent_states`: só as filhas da conversa atual, sem o corte de quando a TUI não aceita envio). O Claude sem
/// terminal não recorta e só tem a `subagents`.
pub(crate) fn actor_states(view: &Value) -> Value {
    if let Some(codex) = view.get("subagent_states").filter(|states| states.is_object()) { return codex.clone(); }
    view["subagents"].as_object()
        .map_or(Value::Null, |all| all.iter().map(|(id, agent)| {
            let mut life = serde_json::json!({"state": agent["state"]});
            if agent["start_time"].is_i64() { life["start_time"] = agent["start_time"].clone(); }
            (id.clone(), life)
        }).collect())
}

fn running(row: &SessionRow, snapshot: Option<&Value>, plugin: Option<&HashMap<String, AgentLife>>) -> (u32, Option<f64>) {
    // Sessão morta não tem subagente vivo, mesmo que o fim dele nunca tenha chegado. O Codex sem terminal que caiu
    // chega aqui `idle` (a classificação estaciona a vista parada), e só o retrato diz que o processo se foi. O Claude
    // nunca publica a vista morta: dormindo, o ator já parou os subagentes dele.
    if row.state == "dead" || snapshot.is_some_and(|s| s["view"]["alive"] == false) { return (0, None); }
    let mut lives = plugin.cloned().unwrap_or_default();
    // A mesma junção da rota `/subagents`. Conta a vista do ator (`subagent_states`, estado cru de cada agente, até
    // quando não dá para enviar), não o `codex_subagents` do estado público: esse é o recorte que os aparelhos veem,
    // só da conversa atual e sem estado quando não dá para enviar.
    let resumed_at = snapshot.map(|s| crate::subagents::lives::merge_lives(&mut lives, &s["view"]["subagent_states"])).unwrap_or_default();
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
    fn listed(name: &str, provider: &str, state: &str, headless: bool, count: u32) -> SessionRow {
        serde_json::from_value(json!({"name": name, "provider": provider, "state": state, "headless": headless,
            "subagents_running": count, "subagents_since": 5.})).unwrap()
    }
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
        let fallen = json!({"view": {"alive": false, "subagent_states": {"x": {"state": "running"}}}});
        assert_eq!(running(&row("idle"), Some(&fallen), Some(&lives)), (0, None), "processo caído não conta");
        let mut rows = vec![row("idle")];
        fill(&mut rows, None, &PluginLives::new());
        assert_eq!((rows[0].subagents_running, rows[0].subagents_since), (0, None));
        assert!(serde_json::to_value(&rows[0]).unwrap().get("subagents_running").is_none(), "zero não vai ao JSON");
    }

    #[test]
    fn the_partial_round_keeps_the_runtime_count_and_recounts_the_plugin_ones() {
        let previous = vec![listed("h", "claude", "working", true, 2), listed("t", "claude", "working", false, 3),
            listed("d", "claude", "working", true, 1), listed("x", "codex", "working", false, 4)];
        let mut rows = vec![listed("h", "claude", "idle", true, 0), listed("t", "claude", "idle", false, 0),
            listed("d", "claude", "dead", true, 0), listed("x", "codex", "idle", false, 0)];
        let plugin = PluginLives::from([("t".to_owned(), HashMap::from([("a".to_owned(), life(AgentState::Running, None))]))]);
        fill_partial(&mut rows, &previous, &plugin);
        let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.subagents_running, r.subagents_since)).collect();
        assert_eq!(got, [("h", 2, Some(5.)), ("t", 1, None), ("d", 0, None), ("x", 4, Some(5.))], "Codex com terminal também vem do runtime");
    }

    #[test]
    fn the_codex_count_reads_the_raw_state_even_when_the_tui_cannot_take_messages() {
        let codex = json!({"subagents": {"c": {"state": null, "can_message": false}, "n": {"state": null}},
            "subagent_states": {"c": {"state": "running"}}});
        assert_eq!(actor_states(&codex), json!({"c": {"state": "running"}}));
        let snapshot = json!({"view": {"subagent_states": actor_states(&codex)}});
        assert_eq!(running(&row("idle"), Some(&snapshot), None), (1, None));
        let claude = json!({"subagents": {"a": {"state": "completed", "run_id": "r", "end_time": 1}}});
        assert_eq!(actor_states(&claude), json!({"a": {"state": "completed"}}));
        assert_eq!(actor_states(&json!({})), Value::Null);
        let opencode = json!({"subagents": {"ses_a": {"state": "running", "start_time": 7_000, "end_time": null}, "ses_b": {"state": "completed", "start_time": null}}});
        let snapshot = json!({"view": {"subagent_states": actor_states(&opencode)}});
        assert_eq!(running(&row("idle"), Some(&snapshot), None), (1, Some(7.)), "o OpenCode diz quando a execução começou");
        assert_eq!(actor_states(&json!({"subagents": null})), Value::Null, "antes de o OpenCode responder");
    }
}
