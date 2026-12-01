//! `orq ball`, `done` e `team`: quem deve trabalho, quem terminou e quem fica no grupo do árbitro.
use serde_json::Value;

use hangar_core::pycompat::py;

use super::args::Parsed;
use super::{Failure, Report, run};
use crate::{state, truthy};

/// `--par` de Task revisada por subagente: um nome, nunca uma sessão.
pub(crate) const SUBAGENT: &str = "subagente";

pub(crate) fn ball(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let st = read_state(dir)?;
    let waiting = names(&st["waiting"]);
    let owners = names(&st["owners"]);
    let arbiter = py::py_str(&st["arbiter"]);
    if parsed.flag("coverage") {
        // all dispensa também o alarme da trilha; owners dispensa só o alarme coletivo.
        let owners_covered = owners.iter().all(|o| waiting.contains(o));
        let answer = if owners_covered && waiting.contains(&arbiter) {
            "all"
        } else if owners_covered && !owners.is_empty() {
            "owners"
        } else {
            "none"
        };
        return Ok(Report::line(answer));
    }
    let mut ball = names(&st["ball"]);
    if parsed.flag("with-arbiter") {
        // A lista do vigia: o árbitro do momento por último, para seguir a sucessão.
        ball.retain(|name| *name != arbiter);
        ball.push(arbiter);
    }
    Ok(Report::line(ball.join(" ")))
}

/// Sessões cuja parte acabou, com o motivo: o vigia as fecha. Nunca o árbitro do momento, nunca
/// executor ou revisor de Task aberta, nunca nome que os eventos não trazem.
pub(crate) fn done(dir: Option<&str>) -> Result<Report, Failure> {
    let d = run::base_dir(dir)?;
    let st = state::read(&d).map_err(Failure::Orq)?;
    let open = crate::array(&st["open"]);
    let busy: Vec<&Value> = open
        .iter()
        .flat_map(|t| ["executor", "par"].map(|k| role(&st, t, k)))
        .collect();
    let mut out: Vec<(Value, String)> = Vec::new();
    let mut set_default = |name: &Value, why: String| {
        if !out.iter().any(|(n, _)| n == name) {
            out.push((name.clone(), why));
        }
    };
    if truthy(&st["ended"]) {
        for row in st["roles"].as_object().into_iter().flat_map(|m| m.values()) {
            for k in ["executor", "par"] {
                if truthy(&row[k]) {
                    set_default(&row[k], "execution ended".into());
                }
            }
        }
    }
    let mut closed: Vec<_> = state::closed(&d).map_err(Failure::Orq)?.into_keys().collect();
    closed.sort();
    for task in closed {
        let task_value = Value::Number(task.to_string().parse().map_err(|_| Failure::Unexpected("Task inválida".into()))?);
        if open.iter().any(|t| crate::integer(t).as_ref() == Some(&task)) {
            continue;
        }
        for k in ["executor", "par"] {
            let name = role(&st, &task_value, k);
            if truthy(name) {
                set_default(name, format!("Task {task} closed"));
            }
        }
    }
    for pair in crate::array(&st["replaced"]) {
        let (from, to) = (&pair[0], &pair[1]);
        if truthy(from) {
            set_default(from, format!("replaced by {}", py::py_str(to)));
        }
    }
    let mut text = String::new();
    for (name, why) in out {
        if busy.contains(&&name) || name == st["arbiter"] || name == SUBAGENT {
            continue;
        }
        text.push_str(&format!("{} {why}\n", py::py_str(&name)));
    }
    Ok(Report { out: text, ..Report::default() })
}

/// Quem precisa estar no grupo do árbitro: executores e revisores das Tasks abertas, depois ele.
pub(crate) fn team(dir: Option<&str>) -> Result<Report, Failure> {
    let st = read_state(dir)?;
    let mut names: Vec<&Value> = Vec::new();
    for t in crate::array(&st["open"]) {
        for k in ["executor", "par"] {
            let name = role(&st, t, k);
            if truthy(name) && !names.contains(&name) && *name != st["arbiter"] && *name != SUBAGENT {
                names.push(name);
            }
        }
    }
    let mut out: Vec<String> = names.into_iter().map(py::py_str).collect();
    out.push(py::py_str(&st["arbiter"]));
    Ok(Report::line(out.join(" ")))
}

fn read_state(dir: Option<&str>) -> Result<Value, Failure> {
    let d = run::base_dir(dir)?;
    state::read(&d).map_err(Failure::Orq)
}

/// `st["roles"].get(task, {}).get(k)`; as chaves do mapa são o número da Task em texto.
pub(crate) fn role<'a>(st: &'a Value, task: &Value, k: &str) -> &'a Value {
    st["roles"]
        .get(task.to_string())
        .and_then(|row| row.get(k))
        .unwrap_or(&Value::Null)
}

fn names(list: &Value) -> Vec<String> {
    crate::array(list).iter().map(py::py_str).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cli::args::{Opt, parse};

    fn run_dir(events: &[Value], closed: &[Value]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("orq.json"), r#"{"arbiter": "arb"}"#).unwrap();
        let lines = |rows: &[Value]| rows.iter().map(|r| format!("{r}\n")).collect::<String>();
        std::fs::write(dir.path().join("eventos.jsonl"), lines(events)).unwrap();
        std::fs::write(dir.path().join("closed.jsonl"), lines(closed)).unwrap();
        dir
    }

    fn start(task: u32, executor: &str, par: &str) -> Value {
        json!({"ts": "2026-12-01T10:00:00-03:00", "tipo": "task_inicio", "task": task, "titulo": "t", "executor": executor, "par": par})
    }

    #[test]
    fn done_lists_closed_and_replaced_sessions_but_never_the_busy_or_the_arbiter() {
        let dir = run_dir(
            &[
                start(1, "ex1", "rev1"),
                start(2, "ex2", "subagente"),
                start(3, "rev1", "rev3"),
                json!({"ts": "2026-12-01T10:01:00-03:00", "tipo": "sessao_trocada", "de": "rev3", "para": "rev4"}),
            ],
            &[json!({"ts": "2026-12-01T10:05:00-03:00", "task": 1, "hash": "abc"}), json!({"ts": "2026-12-01T10:06:00-03:00", "task": 2, "hash": "def"})],
        );
        let path = dir.path().to_str().unwrap();
        // rev1 também fechou a Task 1, mas executa a Task 3, aberta; subagente nunca sai.
        assert_eq!(done(Some(path)).unwrap().out, "ex1 Task 1 closed\nex2 Task 2 closed\nrev3 replaced by rev4\n");
    }

    #[test]
    fn ball_and_team_follow_the_open_tasks() {
        let dir = run_dir(
            &[
                start(1, "ex1", "rev1"),
                start(2, "ex2", "rev2"),
                json!({"ts": "2026-12-01T10:02:00-03:00", "tipo": "entrega", "task": 2, "rodada": 1}),
            ],
            &[],
        );
        let path = dir.path().to_str().unwrap();
        let flags = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
            parse(&args, &[Opt::Flag("with-arbiter"), Opt::Flag("coverage")], Some(&[])).unwrap().unwrap()
        };
        assert_eq!(ball(Some(path), &flags(&[])).unwrap().out, "ex1 rev2\n");
        assert_eq!(ball(Some(path), &flags(&["--with-arbiter"])).unwrap().out, "ex1 rev2 arb\n");
        assert_eq!(ball(Some(path), &flags(&["--coverage"])).unwrap().out, "none\n");
        assert_eq!(team(Some(path)).unwrap().out, "ex1 rev1 ex2 rev2 arb\n");
    }

    #[test]
    fn ball_without_orq_json_fails_with_the_reader_message() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        assert!(matches!(team(Some(path)), Err(Failure::Orq(_))));
    }
}
