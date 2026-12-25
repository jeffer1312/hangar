//! O ranking da pessoa: a última cédula revelada de cada duelo, somada por harness, motor, modelo e esforço, sem a conta.
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::ballot::Tally;
use super::store;
use crate::{record, view};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    harness: String,
    engine: Option<String>,
    model: String,
    effort: Option<String>,
}

impl Key {
    fn of(competitor: &Value) -> Self {
        let text = |field: &str| competitor[field].as_str().map(str::to_owned);
        Self { harness: text("harness").unwrap_or_default(), engine: text("engine"), model: text("model").unwrap_or_default(), effort: text("effort") }
    }

    fn same_model(&self, other: &Self) -> bool {
        (&self.harness, &self.engine, &self.model) == (&other.harness, &other.engine, &other.model)
    }
}

/// O nome sem o esforço e a conta que a troca de agente põe no fim (`Modelo (high, conta)`): a linha soma várias contas, e
/// o esforço tem campo próprio.
fn plain_name<'a>(name: &'a str, effort: Option<&str>) -> &'a str {
    let Some(mark) = effort.map(|effort| format!(" ({effort}")) else { return name };
    match name.rfind(&mark) {
        Some(at) if name[at + mark.len()..].starts_with([',', ')']) => &name[..at],
        _ => name,
    }
}

/// A de mais aproveitamento primeiro.
fn by_share(a: Tally, b: Tally) -> Ordering {
    let share = |own: Tally, other: Tally| u64::from(own.half_points()) * u64::from(other.matches());
    share(b, a).cmp(&share(a, b))
}

/// `{rows, votes, unreadable}`; `unreadable`: duelos de fora porque os votos não se leem.
pub(crate) fn ranking(root: &Path) -> Value {
    let mut found: BTreeMap<Key, (String, Tally)> = BTreeMap::new();
    let (mut votes, mut unreadable) = (0, 0);
    for run_id in view::run_ids(root) {
        let Ok(run) = view::read_run(root, &run_id) else { continue };
        if !record::is_duel(&run) {
            continue;
        }
        let saved = match store::load(root, &run_id) {
            Ok(saved) => saved,
            Err(error) => {
                eprintln!("hangar-server bench: {error}; o duelo fica fora do ranking");
                unreadable += 1;
                continue;
            }
        };
        let Some(ballot) = saved.as_ref().and_then(|saved| saved.ballots.iter().rev().find(|ballot| ballot.revealed_ts.is_some())) else { continue };
        let mut agents: BTreeMap<String, (Key, String)> = BTreeMap::new();
        for exec in view::planned(&run) {
            let Some(competitor) = run["competitors"].as_array().into_iter().flatten().find(|competitor| competitor["id"] == exec.competitor) else { continue };
            let key = Key::of(competitor);
            let name = plain_name(competitor["name"].as_str().unwrap_or(&exec.competitor), key.effort.as_deref()).to_owned();
            agents.insert(exec.id, (key, name));
        }
        for (a, b, choice) in ballot.outcomes() {
            let (Some(a), Some(b)) = (agents.get(a), agents.get(b)) else { continue };
            // O mesmo agente em duas contas contra ele próprio não diz nada.
            if a.0 == b.0 {
                continue;
            }
            votes += 1;
            for ((key, name), won) in [a, b].into_iter().zip(choice.sides()) {
                let row = found.entry(key.clone()).or_insert_with(|| (name.clone(), Tally::default()));
                // O nome mais curto é o que tem menos detalhe da conta.
                if name.chars().count() < row.0.chars().count() {
                    row.0.clone_from(name);
                }
                row.1.count(won);
            }
        }
    }
    let mut rows: Vec<(&Key, &str, Tally)> = found.iter().map(|(key, (name, tally))| (key, name.as_str(), *tally)).collect();
    rows.sort_by(|a, b| by_share(a.2, b.2).then_with(|| b.2.matches().cmp(&a.2.matches())).then_with(|| a.1.cmp(b.1)));
    let listed: Vec<Value> = rows
        .iter()
        .map(|(key, name, tally)| {
            let position = 1 + rows.iter().filter(|other| by_share(other.2, *tally) == Ordering::Less).count();
            // O esforço só distingue quando o mesmo modelo aparece com mais de um.
            let effort = key.effort.as_ref().filter(|_| rows.iter().filter(|other| other.0.same_model(key)).count() > 1);
            let pct = (u64::from(tally.half_points()) * 100 + u64::from(tally.matches())) / (2 * u64::from(tally.matches()));
            json!({"position": position, "name": name, "harness": key.harness, "engine": key.engine, "model": key.model, "effort": effort, "pct": pct, "duels": tally.matches()})
        })
        .collect();
    json!({"rows": listed, "votes": votes, "unreadable": unreadable})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duel::ballot::Choice;
    use crate::duel::store::fixture::{Disk, agent};

    #[test]
    fn the_name_loses_only_what_the_swap_added() {
        for (name, effort, wanted) in [
            ("Codex · GPT (high, trabalho)", Some("high"), "Codex · GPT"),
            ("Codex · GPT (high)", Some("high"), "Codex · GPT"),
            ("Codex · GPT (highway)", Some("high"), "Codex · GPT (highway)"),
            ("Meu agente (casa)", Some("high"), "Meu agente (casa)"),
            ("Codex · GPT", None, "Codex · GPT"),
        ] {
            assert_eq!(plain_name(name, effort), wanted, "{name}");
        }
    }

    /// Duas contas do mesmo modelo somam numa linha e não contam entre si; o esforço aparece só em quem tem dois.
    #[test]
    fn the_ranking_joins_accounts_and_shows_the_effort_only_when_it_tells_apart() {
        let disk = Disk::new();
        let agents = [agent("w", "Forte (high, casa)", "forte", "high"), agent("x", "Forte (high, trabalho)", "forte", "high"), agent("y", "Forte (low)", "forte", "low"), agent("z", "Outro", "outro", "high")];
        disk.duel("r1", 1.0, "done", &["duel-sales"], &agents, &[]);
        let service = disk.service();
        // `w` e `x` ganham de todos, `y` empata com `z`.
        disk.vote_all(&service, "r1", |a, b| match (a.contains("__w") || a.contains("__x"), b.contains("__w") || b.contains("__x")) {
            (true, _) => Choice::A,
            (_, true) => Choice::B,
            _ => Choice::Tie,
        });
        assert_eq!(ranking(&disk.root())["rows"], json!([]), "sem revelar não conta");
        service.duel_reveal("r1").unwrap();
        let board = ranking(&disk.root());
        let row = |position: u64, name: &str, model: &str, effort: Value, pct: u64, duels: u64| {
            json!({"position": position, "name": name, "harness": "claude", "engine": null, "model": model, "effort": effort, "pct": pct, "duels": duels})
        };
        assert_eq!(board["rows"], json!([row(1, "Forte", "forte", json!("high"), 100, 4), row(2, "Forte", "forte", json!("low"), 17, 3), row(2, "Outro", "outro", Value::Null, 17, 3)]));
        assert_eq!((&board["votes"], &board["unreadable"]), (&json!(5), &json!(0)));

        disk.duel("r2", 2.0, "done", &["duel-sales"], &agents, &[]);
        std::fs::write(view::run_dir(&disk.root(), "r2").join("duel.json"), "{").unwrap();
        assert_eq!((&ranking(&disk.root())["votes"], &ranking(&disk.root())["unreadable"]), (&json!(5), &json!(1)), "o duelo ilegível não some calado");
    }
}
