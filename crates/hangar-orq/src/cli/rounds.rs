//! As rodadas de uma Task no `eventos.jsonl`: o objeto entregue e o que um APROVA liberou.
use std::path::Path;

use serde_json::Value;

use hangar_core::pycompat::py;

use super::{Failure, run};

/// `==` do Python entre valores do JSON: `1 == 1.0`.
pub(crate) fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(_), Value::Number(_)) => match (crate::integer(left), crate::integer(right)) {
            (Some(a), Some(b)) => a == b,
            _ => left.as_f64() == right.as_f64(),
        },
        _ => left == right,
    }
}

/// `ev.get(k)`, com ausente como `None`.
pub(crate) fn field<'a>(event: &'a Value, key: &str) -> &'a Value {
    event.get(key).unwrap_or(&Value::Null)
}

/// O `commit` como texto; ausente ou nulo é `None`.
fn object(event: &Value) -> Option<String> {
    match field(event, "commit") {
        Value::Null => None,
        other => Some(py::py_str(other)),
    }
}

/// O objeto (stash) da rodada que o último APROVA desta Task julgou. `code`: só o da fase de
/// código; senão o que libera o commit, que nunca é o da fase de código.
pub(crate) fn approved(d: &Path, task: &Value, code: bool) -> Result<Option<String>, Failure> {
    let events = run::events(d)?;
    let verdict = events.iter().rev().find(|e| {
        crate::kind(e) == "veredito"
            && same(field(e, "task"), task)
            && field(e, "resultado") == "aprova"
            && (field(e, "fase") == "codigo") == code
    });
    let round = match verdict.map(|v| field(v, "rodada")) {
        None | Some(Value::Null) => return Ok(None),
        Some(round) => round.clone(),
    };
    Ok(delivered(&events, task, &round))
}

/// O objeto entregue na rodada `round` da Task.
pub(crate) fn round_object(d: &Path, task: &Value, round: &Value) -> Result<Option<String>, Failure> {
    Ok(delivered(&run::events(d)?, task, round))
}

fn delivered(events: &[Value], task: &Value, round: &Value) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|e| crate::kind(e) == "entrega" && same(field(e, "task"), task) && same(field(e, "rodada"), round))
        .and_then(object)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn run_dir(events: &[Value]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let text: String = events.iter().map(|e| format!("{e}\n")).collect();
        std::fs::write(dir.path().join("eventos.jsonl"), text).unwrap();
        dir
    }

    #[test]
    fn approved_follows_the_phase_of_the_last_aprova() {
        let dir = run_dir(&[
            json!({"tipo": "entrega", "task": 1, "rodada": 1, "commit": "c1"}),
            json!({"tipo": "veredito", "task": 1, "rodada": 1, "resultado": "aprova", "fase": "codigo"}),
            json!({"tipo": "entrega", "task": 1, "rodada": 2, "commit": "c2", "fase": "prova"}),
            json!({"tipo": "veredito", "task": 1, "rodada": 2, "resultado": "aprova", "fase": "prova"}),
            json!({"tipo": "entrega", "task": 2, "rodada": 1, "commit": "x"}),
        ]);
        let one = json!(1);
        assert_eq!(approved(dir.path(), &one, true).unwrap().as_deref(), Some("c1"));
        assert_eq!(approved(dir.path(), &one, false).unwrap().as_deref(), Some("c2"));
        assert_eq!(approved(dir.path(), &json!(2), false).unwrap(), None);
        assert_eq!(round_object(dir.path(), &json!(2), &json!(1.0)).unwrap().as_deref(), Some("x"));
    }
}
