//! `orq event`: valida, confere as travas da rodada, anexa ao `eventos.jsonl` e avisa quem deve agir.
use std::path::Path;

use serde_json::{Map, Value, json};

use hangar_core::pycompat::{py, pyjson};

use super::args::Parsed;
use super::rounds::{field, same};
use super::roster::{SUBAGENT, role};
use super::{Failure, Report, check, events, follow, process, project, rounds, run};

const INT_FIELDS: [&str; 2] = ["task", "rodada"];
const STR_FIELDS: [&str; 15] = [
    "commit", "resultado", "sessao", "motivo", "titulo", "executor", "par", "de", "para", "plano", "branch", "gid",
    "fase", "patch", "ate",
];
/// Ordem dos campos na linha do registro.
const LINE_FIELDS: [&str; 10] = ["resultado", "fase", "commit", "sessao", "ate", "executor", "par", "de", "para", "motivo"];

pub(crate) const OPTIONS: &[super::args::Opt] = {
    use super::args::Opt::{Flag, Value};
    &[
        Value("task"),
        Value("rodada"),
        Value("commit"),
        Value("resultado"),
        Value("sessao"),
        Value("motivo"),
        Value("titulo"),
        Value("executor"),
        Value("par"),
        Value("de"),
        Value("para"),
        Value("plano"),
        Value("branch"),
        Value("gid"),
        Value("fase"),
        Value("patch"),
        Value("ate"),
        Flag("reincide"),
        Value("repo"),
    ]
};

pub(crate) fn event(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let d = run::base_dir(dir)?;
    run::config(&d)?;
    let mut ev = Map::new();
    ev.insert("tipo".into(), json!(parsed.positional(0)));
    for key in INT_FIELDS {
        if let Some(n) = parsed.int(key)? {
            ev.insert(key.into(), json!(n));
        }
    }
    for key in STR_FIELDS {
        if let Some(value) = parsed.value(key) {
            ev.insert(key.into(), json!(value));
        }
    }
    if parsed.flag("reincide") {
        ev.insert("reincide".into(), json!(true));
    }
    let mut ev = Value::Object(ev);
    guard(&d, &mut ev, parsed)?;
    let ev = append(&d, ev)?;
    run::journal_append(&d, &line(&ev))?;
    let kind = crate::kind(&ev).to_owned();
    let task = field(&ev, "task").clone();
    if kind == "entrega" && field(&ev, "fase") != "prova" {
        let commit: String = or_empty(field(&ev, "commit")).chars().take(7).collect();
        let mut text = format!("T{} entregou a rodada {}", py::py_str(&task), py::py_str(field(&ev, "rodada")));
        if !commit.is_empty() {
            text.push_str(&format!(" · {commit}"));
        }
        follow::timeline(&d, "advance", &text, &task);
    }
    if kind == "sessao_trocada" && crate::truthy(field(&ev, "para")) {
        follow::record_session(&d, &py::py_str(field(&ev, "para")), None, &task);
    }
    // Antes dos avisos: o envio que falha não pode custar ao orquestrador o gatilho dele.
    if matches!(kind.as_str(), "entrega" | "veredito") && crate::truthy(&run::config(&d)?["auto"]) {
        if let Some(error) = follow::spawn_advance(&d) {
            let after = format!("{kind} T{}", py::py_str(&task));
            follow::journal_or_warn(&d, &format!("{after}: orq advance not started: {error}"));
            follow::advance_not_started(&d, &after, &task, &error);
        }
    }
    after(&d, &ev)?;
    Ok(Report::line("ok"))
}

/// `(v or "")` de um campo de texto.
fn or_empty(value: &Value) -> String {
    if crate::truthy(value) { py::py_str(value) } else { String::new() }
}

/// As travas de cada tipo, antes de qualquer escrita.
fn guard(d: &Path, ev: &mut Value, parsed: &Parsed) -> Result<(), Failure> {
    let kind = crate::kind(ev).to_owned();
    let task = field(ev, "task").clone();
    if kind == "espera" {
        wait_guard(d, ev)?;
    }
    if kind == "entrega" && field(ev, "fase") != "prova" && !project::plan_of(d)?.checagens.unwrap_or_default().is_empty() {
        let shown = py::py_str(&task);
        let commit = or_empty(field(ev, "commit"));
        if commit.is_empty() {
            return Err(Failure::Orq(format!(
                "the plan declares checks: deliver with `--commit <stash>`, the object `orq check --task {shown}` passed on"
            )));
        }
        if !check::check_ok(d, &task, &commit)? {
            return Err(Failure::Orq(format!(
                "run `orq check --task {shown} --commit {commit}` first: the plan declares checks and none passed on this object"
            )));
        }
    }
    if kind == "entrega" && field(ev, "fase") == "prova" {
        let approved = rounds::approved(d, &task, true)?.unwrap_or_default();
        let given = or_empty(field(ev, "commit"));
        if approved.is_empty() || given.is_empty() || !(approved.starts_with(&given) || given.starts_with(&approved)) {
            let none = |s: &str| if s.is_empty() { "none".to_owned() } else { s.to_owned() };
            return Err(Failure::Orq(format!(
                "the proof must run on the approved code: deliver a code round first (approved code: {}, given: {})",
                none(&approved),
                none(&given)
            )));
        }
        // Prefixo curto nunca chega ao `orq commit`.
        let whole = if approved.chars().count() >= given.chars().count() { approved } else { given };
        ev["commit"] = json!(whole);
    }
    if kind == "veredito" {
        // Veredito sem a fase da rodada mandaria uma rodada de código direto ao commit.
        let events = run::events(d)?;
        let delivered = events.iter().rev().find(|x| {
            crate::kind(x) == "entrega" && same(field(x, "task"), &task) && same(field(x, "rodada"), field(ev, "rodada"))
        });
        if let Some(delivered) = delivered {
            let phase = field(delivered, "fase");
            if crate::truthy(phase) && !same(phase, field(ev, "fase")) {
                return Err(Failure::Orq(format!(
                    "verdict phase must match the delivered round: round {} was delivered with --fase {}",
                    py::py_str(field(ev, "rodada")),
                    py::py_str(phase)
                )));
            }
        }
    }
    if kind == "veredito" && field(ev, "resultado") == "corrige" {
        let patch = or_empty(field(ev, "patch"));
        let patch = if patch.is_empty() { patch } else { run::resolve(&run::expand_user(&patch)).to_string_lossy().into_owned() };
        ev["patch"] = json!(patch);
        check_patch(d, ev)?;
    }
    if kind == "veredito" && *role(&run::state(d)?, &task, "par") == SUBAGENT {
        if let Some(object) = rounds::round_object(d, &task, field(ev, "rodada"))?.filter(|o| !o.is_empty()) {
            let repo = run::repo(parsed, &run::config(d)?)?;
            if !process::git_succeeds(&repo, &["diff", "--quiet", &object, "--"])? {
                return Err(Failure::Orq(format!(
                    "worktree changed during the review of round {}: a reviewer never edits code; restore the round and judge again",
                    py::py_str(field(ev, "rodada"))
                )));
            }
        }
    }
    Ok(())
}

/// Espera só de quem ainda deve algo nesta execução, e com fim no futuro.
fn wait_guard(d: &Path, ev: &Value) -> Result<(), Failure> {
    let st = run::state(d)?;
    // Evento de Task depois de execucao_fim é retomada; espera não reabre a execução.
    if crate::truthy(&st["ended"]) {
        return Err(Failure::Orq("the run has ended (execucao_fim): no wait to record".into()));
    }
    let who = field(ev, "sessao");
    let shown = py::py_str(who);
    if let Some(task) = ev.get("task") {
        let row = st["roles"].get(task.to_string());
        let n = py::py_str(task);
        let Some(row) = row else {
            return Err(Failure::Orq(format!("Task {n} has no task_inicio: a wait names a Task that started")));
        };
        // roles guarda Tasks fechadas; a espera delas esconderia a Task aberta da mesma sessão.
        if !crate::array(&st["open"]).iter().any(|open| same(open, task)) {
            return Err(Failure::Orq(format!("Task {n} is not open: a wait names a started Task not yet closed")));
        }
        let known = [&st["arbiter"], field(row, "executor"), field(row, "par")];
        if !known.iter().any(|k| !k.is_null() && **k != SUBAGENT && same(k, who)) {
            return Err(Failure::Orq(format!("{shown} is neither the arbiter nor an executor or reviewer of Task {n}")));
        }
    }
    let rows = st["roles"].as_object().into_iter().flat_map(|roles| roles.values());
    let mut known: Vec<&Value> = rows.flat_map(|row| row.as_object().into_iter().flat_map(|r| r.values())).collect();
    known.retain(|n| crate::truthy(n) && **n != SUBAGENT);
    known.push(&st["arbiter"]);
    if !known.iter().any(|k| same(k, who)) {
        return Err(Failure::Orq(format!("{shown} is neither the arbiter nor a session of this run")));
    }
    if !until_future(field(ev, "ate")) {
        return Err(Failure::Orq(
            "--ate must be a future ISO-8601 time with offset (date -Iseconds -d '+30 min')".into(),
        ));
    }
    Ok(())
}

fn until_future(deadline: &Value) -> bool {
    py::fromisoformat(crate::text(deadline))
        .filter(|(_, offset)| offset.is_some())
        .and_then(|_| crate::runs::when(deadline))
        .is_some_and(|t| t.timestamp_micros() as f64 / 1e6 > crate::runs::now())
}

/// Patch do revisor é pequeno e fica dentro da rodada; senão é uma reprovação comum.
fn check_patch(d: &Path, ev: &Value) -> Result<(), Failure> {
    let limit = project::plan_of(d)?.correcao.unwrap_or_default();
    if limit.0 == 0.into() {
        return Err(Failure::Orq(
            "corrige is off in the plan (Correção pelo revisor: até 0 linhas): reject the round as usual".into(),
        ));
    }
    let (task, round) = (field(ev, "task"), field(ev, "rodada"));
    let earlier = run::events(d)?.iter().any(|x| {
        crate::kind(x) == "veredito" && same(field(x, "task"), task) && field(x, "resultado") == "corrige"
    });
    if earlier {
        return Err(Failure::Orq("one corrige per Task: reject the round as usual".into()));
    }
    let patch = or_empty(field(ev, "patch"));
    if patch.is_empty() || !Path::new(&patch).is_file() {
        let shown = if patch.is_empty() { "none" } else { patch.as_str() };
        return Err(Failure::Orq(format!("corrige needs --patch <existing file>, got {shown}")));
    }
    let Some(object) = rounds::round_object(d, task, round)?.filter(|o| !o.is_empty()) else {
        return Err(Failure::Orq(format!(
            "round {} of Task {} was never delivered",
            py::py_str(round),
            py::py_str(task)
        )));
    };
    let repo = py::py_str(&run::config(d)?["repo"]);
    let resolved = run::resolve(Path::new(&patch));
    let stat = std::process::Command::new("git")
        .args(["-C", &repo, "apply", "--numstat"])
        .arg(&resolved)
        .stdin(std::process::Stdio::null())
        .output()?;
    if !stat.status.success() {
        return Err(Failure::Orq(format!(
            "patch unreadable: {}",
            process::head(&String::from_utf8_lossy(&stat.stderr))
        )));
    }
    let stdout = String::from_utf8_lossy(&stat.stdout);
    let rows: Vec<Vec<&str>> = stdout
        .lines()
        .filter(|l| l.matches('\t').count() >= 2)
        .map(|l| l.splitn(3, '\t').collect())
        .collect();
    let inside: std::collections::BTreeSet<String> = process::git(
        &repo,
        &["diff", "--name-only", "--no-renames", &format!("{object}^1"), &format!("{object}^2")],
    )?
    .lines()
    .map(str::to_owned)
    .collect();
    let outside: std::collections::BTreeSet<&str> =
        rows.iter().map(|r| r[2]).filter(|p| !inside.contains(*p)).collect();
    if !outside.is_empty() {
        let listed = Value::Array(outside.iter().map(|p| json!(p)).collect());
        return Err(Failure::Orq(format!("patch touches files outside the round: {}", py::py_repr(&listed))));
    }
    // Mudança binária dá "-" nas duas contagens: o teto de linhas não a mede.
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if !rows.iter().all(|r| digits(r[0]) && digits(r[1])) {
        return Err(Failure::Orq("corrige does not take binary changes: reject the round as usual".into()));
    }
    let total: num_bigint::BigInt = rows
        .iter()
        .map(|r| r[0].parse::<num_bigint::BigInt>().unwrap_or_default() + r[1].parse::<num_bigint::BigInt>().unwrap_or_default())
        .sum();
    if total > limit.0 {
        return Err(Failure::Orq(format!(
            "patch changes {total} lines, the plan's limit is {limit}: reject the round as usual"
        )));
    }
    Ok(())
}

/// Grava com `ts` primeiro e as identidades das sessões que o evento nomeia.
pub(crate) fn append(d: &Path, ev: Value) -> Result<Value, Failure> {
    append_in(d, ev, &crate::common::home())
}

/// O `append` com a casa onde moram os sidecars das sessões.
fn append_in(d: &Path, ev: Value, home: &Path) -> Result<Value, Failure> {
    let mut row = Map::new();
    row.insert("ts".into(), json!(run::now()));
    row.extend(ev.as_object().cloned().unwrap_or_default());
    let mut ev = Value::Object(row);
    let errors = events::validate_lines("event", &[pyjson::dumps_unicode(&ev, false).as_str()]);
    if !errors.is_empty() {
        return Err(Failure::Orq(errors.join("\n")));
    }
    match crate::kind(&ev) {
        "task_inicio" => {
            let names = [py::py_str(field(&ev, "executor")), py::py_str(field(&ev, "par"))];
            let names: Vec<&str> = names
                .iter()
                .zip([field(&ev, "executor"), field(&ev, "par")])
                .filter(|(_, v)| !v.is_null())
                .map(|(n, _)| n.as_str())
                .collect();
            ev["session_identities"] = Value::Object(capture_identities_in(d, &names, home)?);
        }
        "sessao_trocada" => {
            let to = field(&ev, "para").clone();
            if to.is_string() {
                let to = py::py_str(&to);
                if let Some(identity) = capture_identities_in(d, &[to.as_str()], home)?.remove(&to).filter(|i| crate::truthy(i)) {
                    ev["session_identity"] = identity;
                }
            }
        }
        _ => {}
    }
    run::append_line(&d.join("eventos.jsonl"), &pyjson::dumps_unicode(&ev, false))?;
    if matches!(crate::kind(&ev), "task_inicio" | "execucao_fim") {
        run::snapshot_plan(d, None);
    }
    Ok(ev)
}

/// A identidade durável de cada sessão nomeada; sem ela, o nome nunca associa outro trabalho.
pub(crate) fn capture_identities(d: &Path, names: &[&str]) -> Result<Map<String, Value>, Failure> {
    capture_identities_in(d, names, &crate::common::home())
}

fn capture_identities_in(d: &Path, names: &[&str], home: &Path) -> Result<Map<String, Value>, Failure> {
    let mut captured = Map::new();
    let mut seen: Vec<&str> = Vec::new();
    for name in names.iter().copied() {
        if name.is_empty() || name == SUBAGENT || seen.contains(&name) {
            continue;
        }
        seen.push(name);
        let identity = if name.contains("::") {
            Err("cannot capture another server's session locally".to_owned())
        } else {
            crate::identity::identity(home, name, "tmux")
        };
        match identity {
            Ok(identity) => {
                captured.insert(name.to_owned(), json!(identity));
            }
            // O registro diz o tipo da falha, como o Python; o texto dela fica fora.
            Err(_) => run::journal_append(d, &format!("session identity unavailable: {name}: OrqError"))?,
        }
    }
    Ok(captured)
}

/// A linha do registro: tipo, Task, rodada e os campos que dizem quem e o quê.
pub(crate) fn line(ev: &Value) -> String {
    let mut parts = vec![py::py_str(field(ev, "tipo"))];
    if let Some(task) = ev.get("task") {
        parts.push(format!("T{}", py::py_str(task)));
    }
    if let Some(round) = ev.get("rodada") {
        parts.push(format!("r{}", py::py_str(round)));
    }
    for key in LINE_FIELDS {
        if let Some(value) = ev.get(key) {
            parts.push(format!("{key}={}", py::py_str(value)));
        }
    }
    if crate::truthy(field(ev, "reincide")) {
        parts.push("reincide".into());
    }
    parts.join(" ")
}

/// APROVA vai só ao executor; o árbitro acorda com DEVOLVIDO e causa repetida. REPROVA não acorda
/// ninguém: o revisor já mandou a receita. APROVA da fase de código manda provar, nunca commitar.
fn after(d: &Path, ev: &Value) -> Result<(), Failure> {
    if crate::kind(ev) != "veredito" {
        return Ok(());
    }
    let st = run::state(d)?;
    let arbiter = py::py_str(&st["arbiter"]);
    let task = field(ev, "task");
    let n = py::py_str(task);
    let round = field(ev, "rodada");
    let r = py::py_str(round);
    let next = crate::integer(round).map_or_else(|| r.clone(), |i| (i.0 + num_bigint::BigInt::from(1)).to_string());
    let executor = role(&st, task, "executor");
    match crate::text(field(ev, "resultado")) {
        "aprova" => {
            if !crate::truthy(executor) {
                return Err(Failure::Orq(format!("Task {n} has no task_inicio: executor unknown")));
            }
            let executor = py::py_str(executor);
            if field(ev, "fase") == "codigo" {
                let object = rounds::approved(d, task, true)?
                    .filter(|o| !o.is_empty())
                    .unwrap_or_else(|| "<the approved stash hash>".into());
                return tell(&executor, &format!(
                    "CODE OK Task {n} round {r}: prove it on this exact code, then `orq event entrega --task {n} --rodada {next} --fase prova --commit {object}`. Do not commit yet."
                ), &arbiter);
            }
            tell(&executor, &format!(
                "APROVA Task {n} round {r}: commit only the Task's paths, by explicit path, then run `orq commit --task {n} --hash <hash>`."
            ), &arbiter)
        }
        "corrige" => tell(&py::py_str(executor), &format!(
            "CORRIGE Task {n} round {r}: the reviewer's patch {} fixes the blockers. Run `orq apply-patch --task {n}` in your worktree (plus `--repo <your worktree>` in a wave); nothing else to decide. If it fails, the patch is your recipe: fix it yourself and deliver round {next} as usual.",
            py::py_str(field(ev, "patch"))
        ), &arbiter),
        result if result == "devolvido" || crate::truthy(field(ev, "reincide")) => {
            let again = if crate::truthy(field(ev, "reincide")) { " (reincide)" } else { "" };
            let report = ev.get("motivo").map_or_else(|| "see the journal".to_owned(), py::py_str);
            tell(&arbiter, &format!(
                "[decisao] Task {n} round {r}: {}{again}. Report: {report}",
                py::py_str(field(ev, "resultado"))
            ), &arbiter)
        }
        _ => Ok(()),
    }
}

/// O evento já está no `eventos.jsonl`: rodar `orq event` de novo o gravaria duas vezes.
fn tell(target: &str, text: &str, arbiter: &str) -> Result<(), Failure> {
    follow::send(target, text, false, false).map_err(|failure| {
        let again = if target == arbiter {
            format!("orq notify {}", crate::roles::quote(text))
        } else {
            format!("hangar-send {} {}", crate::roles::quote(target), crate::roles::quote(text))
        };
        Failure::Orq(format!(
            "{}. The event IS recorded: do not run `orq event` again. Resend with: {again}",
            failure.message()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_journal_line_names_the_round_and_who() {
        let ev = json!({"ts": "x", "tipo": "veredito", "task": 3, "rodada": 2, "resultado": "reprova", "sessao": "rev", "reincide": true, "session_identity": "y"});
        assert_eq!(line(&ev), "veredito T3 r2 resultado=reprova sessao=rev reincide");
    }

    #[test]
    fn an_invalid_event_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let ev = json!({"tipo": "veredito", "task": 1, "rodada": 1, "resultado": "talvez", "sessao": "rev"});
        let Err(Failure::Orq(message)) = append(dir.path(), ev) else { panic!("esperava recusa") };
        assert!(message.starts_with("event:1: resultado 'talvez' fora de"), "{message}");
        assert!(!dir.path().join("eventos.jsonl").exists());
    }

    #[test]
    fn an_event_line_starts_with_ts_and_keeps_unicode() {
        let dir = tempfile::tempdir().unwrap();
        let ev = json!({"tipo": "execucao_fim", "resultado": "concluída"});
        append(dir.path(), ev).unwrap();
        let text = std::fs::read_to_string(dir.path().join("eventos.jsonl")).unwrap();
        assert!(text.starts_with("{\"ts\": \"") && text.ends_with("\"tipo\": \"execucao_fim\", \"resultado\": \"concluída\"}\n"), "{text}");
    }

    /// Casa com o sidecar do Claude sem terminal de cada nome, com a chave `key-<nome>`.
    fn home_with_sidecars(names: &[&str]) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let sidecars = home.path().join(".hangar/claude-headless");
        std::fs::create_dir_all(&sidecars).unwrap();
        for name in names {
            std::fs::write(sidecars.join(format!("{name}.json")), json!({"key": format!("key-{name}")}).to_string()).unwrap();
        }
        home
    }

    #[test]
    fn a_task_start_records_both_session_identities() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_with_sidecars(&["ex1", "rev1"]);
        let ev = json!({"tipo": "task_inicio", "task": 1, "titulo": "t1", "executor": "ex1", "par": "rev1"});
        let ev = append_in(dir.path(), ev, home.path()).unwrap();
        let identities = json!({"ex1": "claude:key-ex1", "rev1": "claude:key-rev1"});
        assert_eq!(ev["session_identities"], identities);
        let written = std::fs::read_to_string(dir.path().join("eventos.jsonl")).unwrap();
        let row: Value = serde_json::from_str(written.trim()).unwrap();
        assert_eq!(row["session_identities"], identities);
    }

    #[test]
    fn a_session_swap_records_the_identity_of_who_comes_in() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_with_sidecars(&["arb2"]);
        let ev = append_in(dir.path(), json!({"tipo": "sessao_trocada", "de": "arb", "para": "arb2"}), home.path()).unwrap();
        assert_eq!(ev["session_identity"], json!("claude:key-arb2"));
    }

    #[test]
    fn a_remote_name_has_no_local_identity() {
        let dir = tempfile::tempdir().unwrap();
        let captured = capture_identities(dir.path(), &["casa::w-t1", "", SUBAGENT]).unwrap();
        assert!(captured.is_empty());
        let journal = std::fs::read_to_string(dir.path().join("registro.md")).unwrap();
        assert!(journal.ends_with(" · session identity unavailable: casa::w-t1: OrqError\n"), "{journal}");
    }
}
