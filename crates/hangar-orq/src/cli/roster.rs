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

    const FUTURE: &str = "2099-01-01T10:00:00+00:00";

    fn at(mut event: Value, ts: &str) -> Value {
        event["ts"] = json!(ts);
        event
    }

    fn delivered(task: u32, round: u32) -> Value {
        json!({"ts": "2026-12-01T10:01:00-03:00", "tipo": "entrega", "task": task, "rodada": round})
    }

    fn verdict(task: u32, result: &str, who: &str) -> Value {
        json!({"ts": "2026-12-01T10:02:00-03:00", "tipo": "veredito", "task": task, "rodada": 1, "resultado": result, "sessao": who})
    }

    fn wait(who: &str, until: &str, task: Option<u32>) -> Value {
        let mut event = json!({"ts": "2026-12-01T10:01:30-03:00", "tipo": "espera", "sessao": who, "ate": until, "motivo": "external job"});
        if let Some(task) = task {
            event["task"] = json!(task);
        }
        event
    }

    /// Saída do `orq ball` com as flags dadas sobre esses eventos.
    fn ball_of(events: &[Value], closed: &[Value], args: &[&str]) -> String {
        let dir = run_dir(events, closed);
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let parsed = parse(&args, &[Opt::Flag("with-arbiter"), Opt::Flag("coverage")], Some(&[])).unwrap().unwrap();
        ball(Some(dir.path().to_str().unwrap()), &parsed).unwrap().out
    }

    fn waiting_of(events: &[Value], closed: &[Value]) -> Value {
        let dir = run_dir(events, closed);
        state::read(dir.path()).unwrap()["waiting"].clone()
    }

    #[test]
    fn a_wait_takes_only_its_owner_off_the_ball_until_the_deadline() {
        let mut events = vec![start(1, "exec1", "rev1"), delivered(1, 1), start(2, "exec2", "rev2")];
        assert_eq!(ball_of(&events, &[], &[]), "rev1 exec2\n");
        events.push(wait("rev1", FUTURE, None));
        assert_eq!(ball_of(&events, &[], &[]), "exec2\n");
        assert_eq!(ball_of(&events, &[], &["--coverage"]), "none\n");
        events.push(wait("exec2", FUTURE, None));
        assert_eq!(ball_of(&events, &[], &["--with-arbiter"]), "arb\n");
        assert_eq!(ball_of(&events, &[], &["--coverage"]), "owners\n");
        events.push(wait("arb", FUTURE, None));
        assert_eq!(ball_of(&events, &[], &["--coverage"]), "all\n");
    }

    #[test]
    fn a_renewed_wait_replaces_the_old_one_and_expires_at_its_deadline() {
        let mut events = vec![start(1, "exec1", "rev1"), delivered(1, 1), wait("rev1", FUTURE, None)];
        events.push(wait("rev1", "2099-06-01T10:00:00+00:00", None));
        assert_eq!(ball_of(&events, &[], &[]), "\n");
        events.push(wait("rev1", "2020-01-01T10:00:00+00:00", None));
        assert_eq!(ball_of(&events, &[], &[]), "rev1\n");
        assert_eq!(ball_of(&events, &[], &["--coverage"]), "none\n");
    }

    #[test]
    fn a_later_event_of_the_task_ends_the_wait() {
        let events = [
            start(1, "exec1", "rev1"),
            delivered(1, 1),
            wait("rev1", FUTURE, Some(1)),
            verdict(1, "reprova", "rev1"),
            delivered(1, 2),
        ];
        assert_eq!(ball_of(&events, &[], &[]), "rev1\n");
    }

    #[test]
    fn a_wait_without_task_ends_on_an_event_of_a_task_its_session_holds() {
        let mut events = vec![start(1, "exec1", "rev1"), wait("exec1", FUTURE, None)];
        assert_eq!(ball_of(&events, &[], &[]), "\n");
        events.extend([delivered(1, 1), verdict(1, "reprova", "rev1")]);
        assert_eq!(ball_of(&events, &[], &[]), "exec1\n");
    }

    #[test]
    fn a_task_event_ends_the_waits_on_that_task_only() {
        let events = [
            start(1, "exec1", "rev1"),
            delivered(1, 1),
            start(2, "exec2", "rev2"),
            wait("exec2", FUTURE, Some(2)),
            wait("arb", FUTURE, Some(1)),
            verdict(1, "reprova", "rev1"),
        ];
        assert_eq!(waiting_of(&events, &[]), json!(["exec2"]));
        assert_eq!(ball_of(&events, &[], &[]), "exec1\n");
    }

    #[test]
    fn a_recorded_event_of_the_waiting_session_ends_only_its_wait() {
        let mut events = vec![
            start(1, "exec1", "rev1"),
            delivered(1, 1),
            start(2, "exec2", "rev2"),
            wait("arb", FUTURE, None),
            wait("exec2", FUTURE, None),
        ];
        assert_eq!(waiting_of(&events, &[]), json!(["arb", "exec2"]));
        events.push(verdict(1, "reprova", "arb"));
        assert_eq!(waiting_of(&events, &[]), json!(["exec2"]));
        assert_eq!(ball_of(&events, &[], &[]), "exec1\n");
    }

    #[test]
    fn a_closed_task_leaves_the_ball_to_the_next_task_and_reopens_for_a_wait() {
        let closed = [json!({"ts": "2026-12-01T10:05:00-03:00", "task": 1, "hash": "abc"})];
        let mut events = vec![start(1, "exec1", "rev1"), delivered(1, 1), at(start(2, "exec1", "rev2"), "2026-12-01T10:06:00-03:00")];
        assert_eq!(ball_of(&events, &closed, &[]), "exec1\n");
        assert_eq!(ball_of(&events, &closed, &["--coverage"]), "none\n");
        events.push(at(start(1, "exec1", "rev1"), "2026-12-01T10:07:00-03:00"));
        events.push(at(wait("exec1", FUTURE, Some(1)), "2026-12-01T10:08:00-03:00"));
        assert_eq!(waiting_of(&events, &closed), json!(["exec1"]));
    }

    #[test]
    fn a_wait_from_a_closed_task_does_not_cover_the_next_task_of_the_same_executor() {
        let closed = [json!({"ts": "2026-12-01T10:05:00-03:00", "task": 1, "hash": "abc"})];
        for task in [Some(1), None] {
            let mut events = vec![start(1, "exec1", "rev1"), wait("exec1", FUTURE, task)];
            assert_eq!(waiting_of(&events, &[]), json!(["exec1"]), "{task:?}");
            events.push(at(start(2, "exec1", "rev2"), "2026-12-01T10:06:00-03:00"));
            assert_eq!(waiting_of(&events, &closed), json!([]), "{task:?}");
            assert_eq!(ball_of(&events, &closed, &[]), "exec1\n", "{task:?}");
            assert_eq!(ball_of(&events, &closed, &["--coverage"]), "none\n", "{task:?}");
        }
    }

    #[test]
    fn a_subagent_is_never_a_session_for_the_ball_nor_the_team() {
        let events = [start(1, "ex", SUBAGENT), delivered(1, 1)];
        assert_eq!(ball_of(&events, &[], &[]), "ex\n");
        let dir = run_dir(&events, &[]);
        assert_eq!(team(Some(dir.path().to_str().unwrap())).unwrap().out, "ex arb\n");
    }

    fn swap(from: &str, to: &str) -> Value {
        json!({"ts": "2026-12-01T10:03:00-03:00", "tipo": "sessao_trocada", "de": from, "para": to})
    }

    fn end() -> Value {
        json!({"ts": "2026-12-01T10:04:00-03:00", "tipo": "execucao_fim", "resultado": "ok"})
    }

    /// A Task fechada pelo `orq commit`, depois dos eventos de 10:00 a 10:04.
    fn closed_task(task: u32) -> Value {
        json!({"ts": "2026-12-01T10:05:00-03:00", "task": task, "hash": "abc"})
    }

    /// O que acontece depois do fechamento.
    fn later(event: Value) -> Value {
        at(event, "2026-12-01T10:06:00-03:00")
    }

    fn done_of(events: &[Value], closed: &[Value]) -> String {
        let dir = run_dir(events, closed);
        done(Some(dir.path().to_str().unwrap())).unwrap().out
    }

    #[test]
    fn the_ball_follows_the_round_the_swap_and_the_end() {
        let mut events: Vec<Value> = Vec::new();
        assert_eq!(ball_of(&events, &[], &[]), "\n");
        events.push(start(1, "ex", "rev"));
        assert_eq!(ball_of(&events, &[], &[]), "ex\n");
        events.push(delivered(1, 1));
        assert_eq!(ball_of(&events, &[], &[]), "rev\n");
        events.push(verdict(1, "reprova", "rev"));
        assert_eq!(ball_of(&events, &[], &[]), "ex\n");
        events.push(swap("ex", "ex2"));
        assert_eq!(ball_of(&events, &[], &[]), "ex2\n");
        events.push(start(2, "ey", "rev2"));
        assert_eq!(ball_of(&events, &[], &[]), "ex2 ey\n");
        events.push(json!({"ts": "2026-12-01T10:03:30-03:00", "tipo": "veredito", "task": 2, "rodada": 1, "resultado": "devolvido", "sessao": "rev2"}));
        assert_eq!(ball_of(&events, &[], &[]), "ex2\n");
        events.push(end());
        assert_eq!(ball_of(&events, &[], &[]), "\n");
    }

    #[test]
    fn work_after_the_end_resumes_without_reviving_an_old_task() {
        let mut events = vec![start(1, "ex", "rev"), delivered(1, 1), end(), later(start(2, "ey", "rev2"))];
        assert_eq!(ball_of(&events, &[], &[]), "ey\n");
        events.push(at(end(), "2026-12-01T10:07:00-03:00"));
        assert_eq!(ball_of(&events, &[], &[]), "\n");
    }

    #[test]
    fn the_arbiter_at_the_end_of_the_ball_is_the_current_one() {
        assert_eq!(ball_of(&[], &[], &["--with-arbiter"]), "arb\n");
        let events = [start(1, "ex", "rev"), swap("arb", "arb2")];
        assert_eq!(ball_of(&events, &[], &["--with-arbiter"]), "ex arb2\n");
        assert_eq!(ball_of(&events, &[], &[]), "ex\n");
    }

    #[test]
    fn done_lists_both_owners_of_a_closed_task_before_the_end() {
        assert_eq!(done_of(&[start(1, "ex1", "rev1")], &[closed_task(1)]), "ex1 Task 1 closed\nrev1 Task 1 closed\n");
    }

    #[test]
    fn done_keeps_the_owners_of_a_reopened_task() {
        let events = [start(1, "ex1", "rev1"), at(start(1, "ex1", "rev1"), "2999-01-01T00:00:00+00:00")];
        assert_eq!(done_of(&events, &[closed_task(1)]), "");
    }

    #[test]
    fn done_never_lists_the_arbiter_nor_the_subagent() {
        assert_eq!(done_of(&[start(1, "arb", SUBAGENT)], &[closed_task(1)]), "");
    }

    #[test]
    fn done_lists_the_successor_of_a_closed_task_and_whom_it_replaced() {
        let events = [start(1, "ex1", "rev1"), swap("rev1", "rev1b")];
        assert_eq!(
            done_of(&events, &[closed_task(1)]),
            "ex1 Task 1 closed\nrev1b Task 1 closed\nrev1 replaced by rev1b\n"
        );
    }

    #[test]
    fn done_skips_whoever_holds_an_open_task_and_every_arbiter_swap() {
        let events = [start(1, "ex1", "rev"), later(start(2, "rev", "ex1")), later(swap("arb", "arb2")), later(swap("arb2", "arb"))];
        assert_eq!(done_of(&events, &[closed_task(1)]), "");
        let events = [start(1, "ex1", "rev"), later(start(2, "ex2", "rev")), later(swap("ex2", "ex3"))];
        assert_eq!(done_of(&events, &[closed_task(1)]), "ex1 Task 1 closed\nex2 replaced by ex3\n");
    }

    #[test]
    fn done_lists_a_swap_only_of_an_executor_or_reviewer() {
        // O árbitro trocado pode ser a sessão coordenadora do próprio usuário.
        let events = [swap("coord", "arb9"), start(1, "ex1", "rev"), swap("ex1", "ex2"), swap("ex2", "ex3")];
        assert_eq!(done_of(&events, &[]), "ex1 replaced by ex2\nex2 replaced by ex3\n");
        assert_eq!(done_of(&[start(1, "ex1", "arb"), swap("arb", "arb2")], &[]), "");
    }

    #[test]
    fn done_after_the_end_lists_the_team_and_new_work_undoes_it() {
        let mut events = vec![start(1, "ex1", "rev"), end()];
        assert_eq!(done_of(&events, &[]), "ex1 execution ended\nrev execution ended\n");
        events.push(later(start(2, "ex2", "rev")));
        assert_eq!(done_of(&events, &[]), "");
    }

    #[test]
    fn done_ignores_a_closed_task_the_events_never_named() {
        assert_eq!(done_of(&[], &[closed_task(9)]), "");
    }

    #[test]
    fn team_holds_the_open_tasks_owners_and_never_crosses_done() {
        let events = [start(1, "ex1", "rev1"), later(start(2, "ex2", "rev2")), later(delivered(2, 1))];
        let dir = run_dir(&events, &[closed_task(1)]);
        let path = dir.path().to_str().unwrap();
        assert_eq!(team(Some(path)).unwrap().out, "ex2 rev2 arb\n");
        assert_eq!(done(Some(path)).unwrap().out, "ex1 Task 1 closed\nrev1 Task 1 closed\n");
    }

    #[test]
    fn ball_without_orq_json_fails_with_the_reader_message() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        assert!(matches!(team(Some(path)), Err(Failure::Orq(_))));
    }
}
