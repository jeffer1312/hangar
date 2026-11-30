//! Composição da intenção de reinício com os processos, o journal e a telemetria desta máquina.
use std::path::Path;
#[cfg(target_os = "linux")]
use std::time::Duration;

use chrono::DateTime;
use serde_json::Value;

use hangar_boot::life::Previous;
pub use hangar_restart_intent::{FILE, Journal, Marked, RestartIntent};
use hangar_restart_intent::{previous_exit, update_run};

#[cfg(target_os = "linux")]
const UNIT: &str = "hangar-backend.service";
#[cfg(target_os = "linux")]
const JOURNAL_WAIT: Duration = Duration::from_secs(3);

/// Grava a intenção com o relógio e a identidade de processo desta máquina.
pub fn mark(intent: &RestartIntent, hangar_dir: &Path) -> Marked {
    intent.mark(hangar_dir, now_secs, same_process)
}

/// O processo da marca de pé ainda é o mesmo: pid e nascimento iguais. Diferente do `life_alive` da
/// subida, este processo conta: quem reinicia pode ser o próprio servidor.
fn same_process(pid: u32, birth: f64) -> bool {
    crate::terminal_facts::agent_birth(pid).is_some_and(|now| crate::terminal_facts::same_birth(now, birth))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

/// `journalctl --user -u hangar-backend.service`: o `Result` da unit já foi zerado quando o serviço
/// sobe de novo, e só a linha "Failed with result" guarda a causa. Fora do Linux, nada.
pub struct SystemdJournal;

impl Journal for SystemdJournal {
    #[cfg(target_os = "linux")]
    fn failed_result(&self, since: Option<&str>) -> Option<String> {
        use std::io::Read as _;
        // Sem o começo da vida, a última linha pode ser de uma queda antiga.
        let since = chrono::DateTime::parse_from_rfc3339(since?).ok()?.timestamp();
        let mut child = std::process::Command::new("journalctl")
            .args(["--user", "-u", UNIT, "--no-pager", "-q", "-o", "cat", &format!("--since=@{since}")])
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null())
            .spawn().ok()?;
        let mut stdout = child.stdout.take()?;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut raw = Vec::new();
            let _ = stdout.read_to_end(&mut raw);
            let _ = sender.send(raw);
        });
        match receiver.recv_timeout(JOURNAL_WAIT) {
            Ok(raw) => {
                let _ = child.wait();
                last_failed_result(&String::from_utf8_lossy(&raw))
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                None
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn failed_result(&self, _since: Option<&str>) -> Option<String> {
        None
    }
}

/// `hangar-backend.service: Failed with result 'oom-kill'.` → `oom-kill`, da última linha assim.
pub fn last_failed_result(journal: &str) -> Option<String> {
    journal.lines().rev().find_map(|line| {
        let rest = &line[line.find("Failed with result '")? + "Failed with result '".len()..];
        Some(rest[..rest.find('\'')?].to_owned()).filter(|result| !result.is_empty())
    })
}

/// Marca este processo de teste como o servidor de pé: a marca de intenção confere pid e nascimento
/// de um processo vivo. Devolve o pid.
#[cfg(test)]
pub(crate) fn mark_this_process_running(hangar_dir: &Path, now: &str) -> u32 {
    let pid = std::process::id();
    hangar_boot::life::mark_running(hangar_dir, pid, crate::terminal_facts::agent_birth(pid), None, now, |_, _| false).unwrap();
    pid
}

/// Subida: a vida anterior vira a linha `hangar_server.saida`, com o journal desta máquina.
/// `update_state`: a pasta do estado da atualização (`<claude>/.hangar-update`).
pub fn record_previous(hangar_dir: &Path, update_state: &Path, previous: Option<&Previous>, pid: Option<u32>,
    errors: impl FnOnce() -> String) -> Vec<Value> {
    let now = now_secs();
    let panic = take_panic(hangar_dir, previous.map_or(pid, |previous| previous.pid));
    let _ = crate::PANIC_MARKER.set(hangar_dir.join(PANIC_FILE));
    let lines = previous_exit(hangar_dir, previous, pid, errors, &SystemdJournal, now, || match crate::update::running_package() {
        Some(package) => update_run(update_state, &package.version, now),
        None => Ok(None),
    });
    remember_exits(&lines, panic.as_deref(), exit_at(previous, now));
    lines
}

/// Quando a vida anterior saiu, para o registro de saúde: a parada gravada; sem ela, esta subida, que viu a saída.
/// O começo da vida, que o `quando` do diário usa na falta das duas, pode ser dias antes da queda.
fn exit_at(previous: Option<&Previous>, now: u64) -> Option<DateTime<chrono::FixedOffset>> {
    let secs = previous.and_then(|previous| previous.stop.as_ref()).and_then(|stop| stop.at).unwrap_or(now);
    DateTime::from_timestamp(i64::try_from(secs).ok()?, 0).map(|at| at.fixed_offset())
}

/// O lugar do último pânico de uma vida (`crate::panic_site`), gravado pelo gancho de pânico.
pub const PANIC_FILE: &str = "server-panic.json";

/// Lê e apaga o pânico gravado; vale só o da vida `pid`.
fn take_panic(hangar_dir: &Path, pid: Option<u32>) -> Option<String> {
    let path = hangar_dir.join(PANIC_FILE);
    let raw = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let pid = pid?;
    let value: Value = serde_json::from_slice(&raw).ok()?;
    if value["pid"].as_u64() != Some(u64::from(pid)) { return None; }
    value["at"].as_str().map(str::to_owned)
}

/// A causa fechada da queda (`events::HEALTH` de `server_exit`) e o lugar do pânico que a explica. O journal vê o
/// pânico como sinal, core dump ou código de saída; falta de memória, prazo e watchdog vencem um pânico que a
/// vida capturou antes.
pub fn crash_cause(cause: Option<&str>, panic_at: Option<&str>) -> (&'static str, Option<String>) {
    use hangar_telemetry::events::{Code, HEALTH};
    let cause = cause.unwrap_or("none");
    if let Some(site) = panic_at.filter(|_| matches!(cause, "none" | "signal" | "core_dump" | "exit_code")) { return ("panic", Some(site.to_owned())); }
    let causes = HEALTH.iter().find(|health| health.code == "server_exit").map_or(&[][..], |health| health.causes);
    (Code::known(cause, causes).as_str(), None)
}

const EXIT_KINDS: &[&str] = &["crash", "update", "requested"];
/// Causas que as marcas, a parada e o journal (`journal_cause` do `hangar_restart_intent`) gravam; outra sai `other`.
const EXIT_CAUSES: &[&str] = &["none", "package", "rollback", "checkout", "migrate", "restart_only", "dev_mode", "sigterm", "sigint",
    "serve_failed", "out_of_memory", "timeout", "signal", "exit_code", "core_dump", "watchdog", "resources", "start_limit_hit"];

/// A queda para o registro de saúde: causa, lugar do pânico e quando a vida saiu.
type Crash = (&'static str, Option<String>, Option<chrono::DateTime<chrono::FixedOffset>>);

/// A saída da vida anterior espera a telemetria, que só abre depois da subida.
static PREVIOUS_EXITS: std::sync::Mutex<Vec<(hangar_telemetry::events::Code, hangar_telemetry::events::Code, Option<Crash>)>> = std::sync::Mutex::new(Vec::new());

fn remember_exits(lines: &[Value], panic: Option<&str>, at: Option<DateTime<chrono::FixedOffset>>) {
    use hangar_telemetry::events::Code;
    let exits = lines.iter().filter(|line| line["evento"] == "hangar_server.saida").map(|line| {
        let crash = (line["tipo"] == "crash").then(|| {
            let (cause, panic_at) = crash_cause(line["causa"].as_str(), panic);
            (cause, panic_at, at)
        });
        (Code::known(line["tipo"].as_str().unwrap_or_default(), EXIT_KINDS), Code::known(line["causa"].as_str().unwrap_or("none"), EXIT_CAUSES), crash)
    });
    PREVIOUS_EXITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).extend(exits);
}

/// `server_exit` da vida anterior, uma vez: a lista se esvazia ao contar. A queda também vira registro de saúde,
/// com a hora em que a vida saiu.
pub fn count_previous_exits(telemetry: &hangar_telemetry::Telemetry) {
    use hangar_telemetry::events::{Dims, Event};
    let exits = std::mem::take(&mut *PREVIOUS_EXITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    for (kind, cause, crash) in exits {
        telemetry.count(Event::ServerExit, Dims::new().with("kind", kind).with("cause", cause), 1);
        if let Some((cause, panic_at, at)) = crash {
            let extra = panic_at.map(|site| ("panic_at", site)).into_iter().collect();
            crate::telemetry_hooks::report_health("server_exit", cause, hangar_usage_diary::Severity::Error, None, extra, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_api::status::ExitKind;
    use hangar_boot::life::Stop;
    use hangar_restart_intent::ExitRecord;
    use serde_json::json;

    const NOW: u64 = 1_800_000_000;
    fn life(pid: u32, unclean: bool, stop: Option<(&str, bool)>) -> Previous {
        Previous { pid: Some(pid), started: Some("2026-11-17T10:00:00-03:00".into()), unclean,
            stop: stop.map(|(cause, failed)| Stop { cause: Some(cause.into()), failed, at: None }) }
    }

    #[test]
    fn telemetry_a_crash_is_the_panic_only_when_the_journal_saw_the_abort() {
        let site = "crates.hangar-server.src.side:12";
        assert_eq!(crash_cause(Some("out_of_memory"), None), ("out_of_memory", None));
        assert_eq!(crash_cause(None, None), ("none", None));
        assert_eq!(crash_cause(Some("algo_novo"), None), ("other", None));
        for seen in [None, Some("signal"), Some("core_dump"), Some("exit_code")] {
            assert_eq!(crash_cause(seen, Some(site)), ("panic", Some(site.to_owned())), "{seen:?}");
        }
        for won in ["out_of_memory", "watchdog", "timeout"] {
            assert_eq!(crash_cause(Some(won), Some(site)).0, won, "um pânico capturado antes não explica {won}");
        }
    }

    #[test]
    fn telemetry_the_panic_mark_is_read_once_and_only_for_its_life() {
        let dir = tempfile::tempdir().unwrap();
        let mark = |pid: u32| std::fs::write(dir.path().join(PANIC_FILE), json!({"pid": pid, "at": "crates.x:1"}).to_string()).unwrap();
        mark(7);
        assert_eq!(take_panic(dir.path(), Some(7)).as_deref(), Some("crates.x:1"));
        assert_eq!(take_panic(dir.path(), Some(7)), None, "uma vez");
        mark(8);
        assert_eq!(take_panic(dir.path(), Some(7)), None, "pânico de outra vida");
        assert!(!dir.path().join(PANIC_FILE).exists());
    }

    /// A queda sem parada gravada não leva o começo da vida como hora: leva a da subida que a viu.
    #[test]
    fn health_exit_time_is_the_recorded_stop_or_this_boot() {
        let boot = Some(DateTime::parse_from_rfc3339("2027-01-15T08:00:00Z").unwrap());
        let stop = Some(DateTime::parse_from_rfc3339("2027-01-15T07:59:10Z").unwrap());
        assert_eq!(exit_at(Some(&life(41, true, None)), NOW), boot, "sem parada: nunca o começo da vida");
        let mut stopped = life(41, true, Some(("serve_failed", true)));
        stopped.stop.as_mut().unwrap().at = Some(NOW - 50);
        assert_eq!(exit_at(Some(&stopped), NOW), stop);
        assert_eq!(exit_at(None, NOW), boot);
    }

    #[test]
    fn exit_journal_result_comes_from_the_last_failure() {
        let journal = "Started hangar-backend.service.\n\
            hangar-backend.service: Main process exited, code=killed, status=9/KILL\n\
            hangar-backend.service: Failed with result 'signal'.\n\
            hangar-backend.service: A process of this unit has been killed by the OOM killer.\n\
            hangar-backend.service: Failed with result 'oom-kill'.\n\
            hangar-backend.service: Scheduled restart job, restart counter is at 3.\n";
        assert_eq!(last_failed_result(journal).as_deref(), Some("oom-kill"));
        assert_eq!(last_failed_result("Started hangar-backend.service.\n"), None);
    }

    /// C2 de ponta a ponta: a linha passa pelo gravador real do diário e volta pelo leitor da tela.
    /// A hora da saída é o `quando`, não o `ts` da subida que gravou a linha.
    #[test]
    fn exit_line_round_trips_through_the_diary() {
        let dir = tempfile::tempdir().unwrap();
        let now = DateTime::from_timestamp(i64::try_from(NOW).unwrap(), 0).unwrap();
        let update = ExitRecord { kind: ExitKind::Update, cause: Some("package".into()), from: Some("0.1.0.9000".into()),
            to: Some("0.1.0.9010".into()), when: Some("2027-01-13T08:00:00Z".into()) };
        let crash = ExitRecord { kind: ExitKind::Crash, cause: Some("out_of_memory".into()), from: None, to: None, when: Some("2027-01-14T08:00:00Z".into()) };
        let old = ExitRecord { kind: ExitKind::Crash, cause: None, from: None, to: None, when: Some("2027-01-07T08:00:00Z".into()) };
        let lines = [update.line(None), crash.line(Some("06:11:58 code=a | 06:11:59 code=b")), old.line(None)];
        hangar_core::diag::write_diary(dir.path(), &lines, now.with_timezone(&chrono::Local)).unwrap();
        let exits = hangar_status::diary::DiaryReader::at(dir.path().to_owned()).exits(now).unwrap();
        assert_eq!(exits.items, [
            hangar_api::status::Exit { ts: update.when.clone().unwrap(), kind: ExitKind::Update, cause: Some("package".into()),
                from: Some("0.1.0.9000".into()), to: Some("0.1.0.9010".into()), error_lines: vec![] },
            hangar_api::status::Exit { ts: crash.when.clone().unwrap(), kind: ExitKind::Crash, cause: Some("out_of_memory".into()),
                from: None, to: None, error_lines: vec!["06:11:58 code=a".into(), "06:11:59 code=b".into()] },
        ], "a saída de 8 dias atrás fica fora da janela mesmo gravada hoje");
    }

    /// Servidor que morreu sem gravar a parada deixa `running` no arquivo: ele não ganha marca (ela
    /// esconderia a queda), e a marca de quem morreu depois dela fica mesmo com o reinício falhando.
    #[cfg(unix)]
    #[test]
    fn stop_intent_follows_the_process_not_the_running_flag() {
        let dir = tempfile::tempdir().unwrap();
        let hangar = dir.path();
        hangar_boot::life::mark_running(hangar, 41, Some(41.0), None, "agora", |_, _| false).unwrap();
        let _ = mark(&RestartIntent::new(ExitKind::Update, "migrate"), hangar);
        assert!(!hangar.join(FILE).exists(), "pid 41 com esse nascimento não está de pé");

        let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = child.id();
        let proof = std::panic::catch_unwind(|| {
            let birth = crate::terminal_facts::agent_birth(pid).unwrap();
            hangar_boot::life::mark_running(hangar, pid, Some(birth), None, "agora", |_, _| false).unwrap();
            let marked = mark(&RestartIntent::new(ExitKind::Update, "package"), hangar);
            assert!(hangar.join(FILE).exists());
            marked
        });
        child.kill().unwrap();
        child.wait().unwrap();
        proof.unwrap().restart_failed();
        assert!(hangar.join(FILE).exists(), "o servidor saiu sem `end`: a marca explica essa saída");
    }
}
