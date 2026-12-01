//! `orq batch take`: as provas pendentes viram o próximo lote.
use std::fs;
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use hangar_core::pycompat::{py, pyjson};

use super::{Failure, Report, run};

pub(crate) fn take(dir: Option<&str>, parsed: &super::args::Parsed) -> Result<Report, Failure> {
    parsed.choice(0, "action", &["take"])?;
    let d = run::base_dir(dir)?;
    match take_batch(&d, false, None)? {
        Some(line) => Ok(Report::line(line)),
        None => Ok(Report::line("no pending proof")),
    }
}

/// As provas pendentes (ou `given`) viram o próximo lote; a linha dele, ou `None` sem prova
/// pendente. `dry`: só a linha, nada gravado.
pub(crate) fn take_batch(d: &Path, dry: bool, given: Option<&[Value]>) -> Result<Option<String>, Failure> {
    let batches = run::jsonl(&d.join("prova-lotes.jsonl"))?;
    let pending = match given {
        Some(given) => given.to_vec(),
        None => pending_proofs(d, &batches)?,
    };
    if pending.is_empty() {
        return Ok(None);
    }
    // Relativo no plano; a sessão de prova roda em outro lugar e precisa de um caminho que abra.
    let config = run::config(d)?;
    let plan = config.get("plan").and_then(Value::as_str).ok_or_else(|| Failure::Unexpected("orq.json sem plan".into()))?;
    let plan = run::resolve(&run::expand_user(plan));
    let base = plan.parent().unwrap_or(&plan).to_owned();
    let n = batches.len() + 1;
    let tasks: Vec<Value> = pending.iter().map(|p| task_of(p).clone()).collect();
    if !dry {
        let record = json!({"ts": run::now(), "lote": n, "tasks": tasks});
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.join("prova-lotes.jsonl"))?
            .write_all(format!("{}\n", pyjson::dumps(&record, false)).as_bytes())?;
        let names: Vec<String> = pending.iter().map(|p| format!("T{}", py::py_str(task_of(p)))).collect();
        run::journal_append(d, &format!("proof batch {n} taken: {}", names.join(" ")))?;
    }
    let items: Vec<String> = pending
        .iter()
        .map(|p| {
            let roteiro = run::normalize(&base.join(crate::text(&p["roteiro"])));
            let hash: String = crate::text(&p["hash"]).chars().take(12).collect();
            format!("T{} {} {hash}", py::py_str(task_of(p)), roteiro.display())
        })
        .collect();
    Ok(Some(format!("lote {n}: {}", items.join(" "))))
}

pub(crate) fn pending_proofs(d: &Path, batches: &[Value]) -> Result<Vec<Value>, Failure> {
    let taken: Vec<&Value> = batches.iter().flat_map(|b| crate::array(&b["tasks"])).collect();
    Ok(run::jsonl(&d.join("prova-fila.jsonl"))?
        .into_iter()
        .filter(|f| !taken.contains(&task_of(f)))
        .collect())
}

fn task_of(row: &Value) -> &Value {
    row.get("task").unwrap_or(&Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_proofs_become_the_next_batch_once() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        fs::create_dir(d.join("plano")).unwrap();
        fs::write(d.join("orq.json"), json!({"arbiter": "arb", "plan": d.join("plano").join("p.md")}).to_string()).unwrap();
        fs::write(d.join("prova-lotes.jsonl"), "{\"ts\": \"x\", \"lote\": 1, \"tasks\": [1]}\n").unwrap();
        fs::write(
            d.join("prova-fila.jsonl"),
            "{\"task\": 1, \"roteiro\": \"r/1.md\", \"hash\": \"aaaaaaaaaaaaaaaa\"}\n{\"task\": 2, \"roteiro\": \"./r/2.md\", \"hash\": \"0123456789abcdef\"}\n",
        )
        .unwrap();
        assert!(take_batch(d, true, None).unwrap().unwrap().starts_with("lote 2: T2 "));
        assert!(!fs::read_to_string(d.join("prova-lotes.jsonl")).unwrap().contains("\"lote\": 2"), "dry grava nada");
        let line = take_batch(d, false, None).unwrap().unwrap();
        let base = hangar_core::fs::without_verbatim(fs::canonicalize(d.join("plano")).unwrap());
        let roteiro = run::normalize(&base.join("r").join("2.md"));
        assert_eq!(line, format!("lote 2: T2 {} 0123456789ab", roteiro.display()));
        let batches = fs::read_to_string(d.join("prova-lotes.jsonl")).unwrap();
        let last = batches.lines().last().unwrap();
        assert!(last.starts_with("{\"ts\": \"") && last.ends_with("\", \"lote\": 2, \"tasks\": [2]}"), "{last}");
        assert!(take_batch(d, false, None).unwrap().is_none());
    }
}
