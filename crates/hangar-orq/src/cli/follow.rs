//! O que acontece depois de gravar: recado pelo `hangar-send`, linha do tempo, `sessions.jsonl`,
//! o árbitro acordado pelo orquestrador e a passada do `orq advance` em segundo plano.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};

use hangar_core::pycompat::{py, pyjson};

use super::process::{self, Ended};
use super::{Failure, rounds, run};

/// Backend pendurado não pendura a sessão que chamou o orq.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const MUX_TIMEOUT: Duration = Duration::from_secs(5);

static SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("--session-id[ =]([0-9a-fA-F-]{36})").expect("regex fixa"));

/// Aviso no stderr na hora, como o `print(..., file=sys.stderr)` do Python.
pub(crate) fn warn(text: &str) {
    eprintln!("{text}");
}

/// Acorda uma sessão pelo `hangar-send`, com a identidade de quem chamou; `panel` manda como
/// aviso do painel, sem o `[de: …]`. `ORQ_SEND`: testes.
pub(crate) fn send(target: &str, text: &str, tmux: bool, panel: bool) -> Result<(), Failure> {
    let program = std::env::var_os("ORQ_SEND").unwrap_or_else(|| "hangar-send".into());
    send_with(&program, target, text, tmux, panel, SEND_TIMEOUT)
}

fn send_with(
    program: &std::ffi::OsStr,
    target: &str,
    text: &str,
    tmux: bool,
    panel: bool,
    timeout: Duration,
) -> Result<(), Failure> {
    let mut command = Command::new(program);
    if tmux {
        command.arg("--tmux");
    }
    // Sempre explícito: o valor herdado do ambiente não pode reetiquetar o recado de uma sessão.
    command.args([target, text]).env("HANGAR_SEND_PAINEL", if panel { "1" } else { "0" });
    match process::captured(&mut command, timeout) {
        Ok((Ended::Exited(status), _, _)) if status.success() => Ok(()),
        Ok((Ended::Exited(status), _, err)) => Err(Failure::Orq(format!(
            "hangar-send {target} failed (rc={}): {}",
            process::return_code(status),
            process::head(&err)
        ))),
        Ok((Ended::TimedOut, _, _)) => {
            Err(Failure::Orq(format!("hangar-send {target} did not answer in {}s", timeout.as_secs())))
        }
        Err(error) => Err(Failure::Orq(format!("hangar-send {target} not started: {error}"))),
    }
}

/// Execução do orquestrar-auto; `orq.json` ilegível é execução comum.
pub(crate) fn is_auto(d: &Path) -> bool {
    matches!(crate::runs::optional_json(&d.join("orq.json")), Ok(Some(config)) if config.get("auto") == Some(&Value::Bool(true)))
}

/// Uma linha do que o orquestrador fez, para a linha da execução no Hangar. Só em execução auto;
/// o nome do arquivo leva a execução, para duas nunca dividirem o id do SSE.
pub(crate) fn timeline(d: &Path, kind: &str, text: &str, task: &Value) {
    if !is_auto(d) {
        return;
    }
    let row = json!({"ts": run::now(), "kind": kind, "text": text, "task": task});
    // Visão da execução: perder a linha nunca custa o recado ao árbitro.
    if let Err(error) = run::append_line(&crate::runs::timeline_path(d), &pyjson::dumps_unicode(&row, false)) {
        warn(&format!("orq: timeline not written: {error}"));
    }
}

/// Registro que não se escreve não custa o próximo passo de quem chamou.
pub(crate) fn journal_or_warn(d: &Path, text: &str) {
    if let Err(error) = run::journal_append(d, text) {
        warn(&format!("orq: warning: journal not written ({error}): {text}"));
    }
}

/// Uma linha em `sessions.jsonl`: visão do Hangar, nunca custa o passo de quem chama.
pub(crate) fn record_session(d: &Path, name: &str, role: Option<&str>, task: &Value) {
    let written = session_ids(&crate::common::home(), name).and_then(|ids| {
        let mut row = Map::new();
        row.insert("ts".into(), json!(run::now()));
        row.insert("name".into(), json!(name));
        row.insert("role".into(), role.map_or(Value::Null, |r| json!(r)));
        row.insert("task".into(), task.clone());
        row.extend(ids);
        run::append_line(&d.join("sessions.jsonl"), &pyjson::dumps_unicode(&Value::Object(row), false))
            .map_err(|e| e.to_string())
    });
    if let Err(error) = written {
        journal_or_warn(d, &format!("sessions.jsonl not written for {name}: {error}"));
    }
}

/// Como achar o transcript de uma sessão do time depois que ela fecha: ids, nunca o caminho (o
/// rollout do Codex só nasce no primeiro turno).
fn session_ids(home: &Path, name: &str) -> Result<Map<String, Value>, String> {
    let mut ids: Map<String, Value> =
        ["provider", "session_id", "config_dir", "thread_id", "codex_home"].iter().map(|k| ((*k).to_owned(), Value::Null)).collect();
    for (sub, default) in [("claude-headless", "claude"), ("codex-sessions", "codex")] {
        let sidecar = home.join(".hangar").join(sub).join(format!("{name}.json"));
        if !sidecar.exists() {
            continue;
        }
        let found = crate::runs::json(&sidecar).map_err(|e| e.to_string())?;
        let found = found.as_object().ok_or("sidecar não é um objeto JSON")?;
        for (key, value) in &mut ids {
            *value = found.get(key).cloned().unwrap_or(Value::Null);
        }
        let provider = found.get("provider").filter(|p| crate::truthy(p)).cloned().unwrap_or_else(|| json!(default));
        ids.insert("provider".into(), provider);
        return Ok(ids);
    }
    let target = format!("={name}:");
    let shown = crate::bounded("tmux", &["display", "-p", "-t", &target, "#{pane_start_command}"], None, MUX_TIMEOUT)
        .map_err(|e| e.to_string())?;
    let start = String::from_utf8_lossy(&shown.stdout);
    let id = SESSION_ID.captures(&start).filter(|_| shown.status.success()).map(|m| m[1].to_owned());
    if let Some(id) = id {
        let session = format!("={name}");
        let env = crate::bounded("tmux", &["show-environment", "-t", &session, "CLAUDE_CONFIG_DIR"], None, MUX_TIMEOUT)
            .map_err(|e| e.to_string())?;
        let env = String::from_utf8_lossy(&env.stdout);
        let config = py::strip(&env).strip_prefix("CLAUDE_CONFIG_DIR=").map_or(Value::Null, |dir| json!(dir));
        ids.insert("provider".into(), json!("claude"));
        ids.insert("session_id".into(), json!(id));
        ids.insert("config_dir".into(), config);
    }
    Ok(ids)
}

/// O texto do aviso do painel: ninguém responde a ele como se fosse uma sessão.
pub(crate) fn orchestrator_tag(d: &Path) -> Result<String, Failure> {
    let events = run::events(d)?;
    let start = events.iter().rev().find(|e| crate::kind(e) == "execucao_inicio");
    let gid = start
        .map(|e| rounds::field(e, "gid"))
        .filter(|gid| crate::truthy(gid))
        .map(py::py_str)
        .unwrap_or_else(|| d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(format!("[painel: orquestrador {gid}] "))
}

/// O árbitro, pelo orquestrador. Registro e linha do tempo antes: o envio que falha ainda deixa rastro.
fn wake(d: &Path, text: &str, line: &str, task: &Value, kind: &str) -> Result<(), Failure> {
    run::journal_append(d, &format!("orchestrator → arbiter: {text}"))?;
    timeline(d, kind, line, task);
    let arbiter = py::py_str(&run::state(d)?["arbiter"]);
    send(&arbiter, &format!("{}{text}", orchestrator_tag(d)?), false, true)
}

/// Falha que só o árbitro resolve; o envio que também falha fica no registro. Nunca falha: quem
/// chama ainda tem o aviso ou a passada para rodar.
pub(crate) fn wake_or_journal(d: &Path, text: &str, line: &str, task: &Value) {
    if let Err(failure) = wake(d, text, line, task, "failed") {
        journal_or_warn(d, &format!("arbiter not woken: {}", failure.message()));
    }
}

/// Ninguém mais integra nem libera a próxima Task: o árbitro fica sabendo.
pub(crate) fn advance_not_started(d: &Path, after: &str, task: &Value, error: &str) {
    let head: String = error.chars().take(200).collect();
    wake_or_journal(
        d,
        &format!(
            "[decisao] After {after}: orq advance did not start ({error}). The watchdog's next cycle retries it; if this repeats, run `orq advance` by hand."
        ),
        &format!("não consegui iniciar o orq advance depois de {after}: {head}"),
        task,
    );
}

/// `orq advance` em sessão própria, saída em `<dir>/advance.log`: o turno de quem chamou nunca
/// espera merge e checagem, e a passada que morre o vigia retoma. `None` quando começou; senão o
/// erro, já avisado no stderr.
pub(crate) fn spawn_advance(d: &Path) -> Option<String> {
    let started = (|| -> io::Result<()> {
        let log = fs::OpenOptions::new().create(true).append(true).open(d.join("advance.log"))?;
        // Pelo roteador, que acha o `hangar-server` em uso a cada chamada: a atualização ou o
        // `cargo-pinned` troca o binário enquanto este processo roda. Sem ele (ou no Windows, onde
        // ele é sh), o próprio executável.
        let mut command = match std::env::var_os("ORQ_ROUTER").filter(|r| cfg!(unix) && !r.is_empty()) {
            Some(router) => Command::new(router),
            None => {
                let mut own = Command::new(std::env::current_exe()?);
                own.arg("orq");
                own
            }
        };
        command
            .arg("--dir")
            .arg(run::resolve(d))
            .arg("advance")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            // A pasta da execução, nunca a de quem chamou: a worktree da Task apagada no fim da
            // execução não pode ser a pasta de uma passada ainda rodando.
            .current_dir(d);
        spawn_detached(&mut command)
    })();
    match started {
        Ok(()) => None,
        Err(error) => {
            warn(&format!("orq: warning: orq advance not started: {error}"));
            Some(error.to_string())
        }
    }
}

/// O roteador que chamou este processo (ele exporta `ORQ_ROUTER`): o pacote de revisão o cita no
/// comando do veredito, e a passada do `advance` acha os moldes de kick-off ao lado dele.
pub(crate) fn router() -> io::Result<PathBuf> {
    let installed = crate::common::home().join(".claude").join("skills").join("orquestrar").join("scripts").join("orq");
    std::env::var_os("ORQ_ROUTER")
        .filter(|r| !r.is_empty())
        .map(PathBuf::from)
        .or_else(|| installed.is_file().then_some(installed))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "roteador do orq não encontrado (ORQ_ROUTER)"))
}

/// `start_new_session`: a passada sobrevive ao fim do terminal de quem a pediu.
#[cfg(unix)]
fn spawn_detached(command: &mut Command) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    // SAFETY: entre o fork e o exec só roda setsid, que é async-signal-safe e não aloca.
    unsafe {
        command.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    command.spawn().map(drop)
}

/// Fora do Job de quem chamou: Job que mata os filhos ao fechar levaria a passada junto com o
/// `orq commit`/`orq event` que a disparou.
#[cfg(windows)]
fn spawn_detached(command: &mut Command) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW: o Ctrl+C do console de quem chamou não a
    // alcança, e nenhuma janela abre.
    const DETACHED: u32 = 0x0000_0200 | 0x0800_0000;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    command.creation_flags(DETACHED | CREATE_BREAKAWAY_FROM_JOB);
    match command.spawn() {
        Ok(child) => {
            drop(child);
            Ok(())
        }
        // Job sem permissão de saída recusa com acesso negado: a passada nasce dentro dele.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            command.creation_flags(DETACHED);
            command.spawn().map(drop)
        }
        Err(error) => Err(error),
    }
}

#[cfg(not(any(unix, windows)))]
fn spawn_detached(command: &mut Command) -> io::Result<()> {
    command.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_only_in_auto_runs_and_named_by_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        timeline(d, "advance", "nada", &Value::Null);
        assert!(!crate::runs::timeline_path(d).exists());
        fs::write(d.join("orq.json"), json!({"arbiter": "arb", "auto": true}).to_string()).unwrap();
        timeline(d, "advance", "T4 entregou a rodada 2 · 3b799e6", &json!(4));
        let text = fs::read_to_string(crate::runs::timeline_path(d)).unwrap();
        let row: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!((&row["kind"], &row["text"], &row["task"]), (&json!("advance"), &json!("T4 entregou a rodada 2 · 3b799e6"), &json!(4)));
        assert!(text.starts_with("{\"ts\": \""), "{text}");
    }

    #[test]
    fn session_ids_come_from_the_sidecar() {
        let home = tempfile::tempdir().unwrap();
        let side = home.path().join(".hangar").join("codex-sessions");
        fs::create_dir_all(&side).unwrap();
        fs::write(side.join("w-arb.json"), json!({"thread_id": "t1", "codex_home": "/c"}).to_string()).unwrap();
        let ids = session_ids(home.path(), "w-arb").unwrap();
        assert_eq!(Value::Object(ids), json!({"provider": "codex", "session_id": null, "config_dir": null, "thread_id": "t1", "codex_home": "/c"}));
    }

    #[test]
    fn session_ids_of_a_claude_sidecar() {
        let home = tempfile::tempdir().unwrap();
        let side = home.path().join(".hangar").join("claude-headless");
        fs::create_dir_all(&side).unwrap();
        let sidecar = json!({"name": "w-t4", "provider": "claude", "session_id": "de3d45d5-a9c1-436b-b324-607f23b74058", "config_dir": "/home/x/.claude-200-01"});
        fs::write(side.join("w-t4.json"), sidecar.to_string()).unwrap();
        let ids = session_ids(home.path(), "w-t4").unwrap();
        assert_eq!(
            Value::Object(ids),
            json!({"provider": "claude", "session_id": "de3d45d5-a9c1-436b-b324-607f23b74058", "config_dir": "/home/x/.claude-200-01", "thread_id": null, "codex_home": null})
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_hung_send_is_an_error_at_its_deadline() {
        // `sh -c 'sleep 5'` faz o hangar-send pendurado: script gravado na hora pode dar ETXTBSY.
        // Sem o prazo, o sleep acaba bem e a chamada daria Ok.
        let hung = send_with(std::ffi::OsStr::new("sh"), "-c", "sleep 5", false, false, Duration::from_millis(200));
        let message = match hung {
            Err(Failure::Orq(message)) => message,
            other => panic!("esperava estouro do prazo: {other:?}"),
        };
        assert!(message.contains("did not answer"), "{message}");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_opened_through_a_symlink_writes_the_timeline_its_reader_finds() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("2026-09-28-real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("orq.json"), json!({"arbiter": "arb", "auto": true}).to_string()).unwrap();
        let link = root.path().join("2026-09-28-link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        timeline(&link, "advance", "linha", &Value::Null);
        let path = crate::runs::timeline_path(&link);
        assert_eq!(path.file_name().unwrap(), "timeline-2026-09-28-real.jsonl");
        assert_eq!(fs::read_to_string(&path).unwrap().matches("linha").count(), 1);
        assert!(real.join("timeline-2026-09-28-real.jsonl").exists());
    }

    #[test]
    fn a_wake_that_cannot_even_be_journaled_never_panics() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("registro.md")).unwrap();
        wake_or_journal(dir.path(), "x", "x", &Value::Null);
    }

    #[test]
    fn the_orchestrator_line_has_no_sender() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("orq.json"), json!({"arbiter": "arb", "auto": true}).to_string()).unwrap();
        timeline(dir.path(), "advance", "linha", &Value::Null);
        let text = fs::read_to_string(crate::runs::timeline_path(dir.path())).unwrap();
        let row: Value = serde_json::from_str(text.trim()).unwrap();
        assert!(row.get("from").is_none(), "{row}");
    }
}
