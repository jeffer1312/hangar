//! Composição da intenção de reinício com os processos, o journal e a telemetria desta máquina.
use std::path::Path;
#[cfg(target_os = "linux")]
use std::time::Duration;

use chrono::DateTime;
use serde_json::Value;

use hangar_boot::life::Previous;
use hangar_boot::trace::Trace;
use hangar_usage_diary::Severity;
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
/// sobe de novo, e só a linha "Failed with result" guarda a causa. Fora do Linux, nada. Guarda o texto lido
/// para a faixa do código de saída (`exit`) sair da mesma leitura.
#[derive(Default)]
pub struct SystemdJournal { seen: std::sync::Mutex<Option<String>> }

impl SystemdJournal {
    /// A faixa da última saída do processo principal na última leitura.
    fn exit(&self) -> Option<&'static str> {
        self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref().and_then(last_main_exit)
    }
}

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
                let text = String::from_utf8_lossy(&raw).into_owned();
                let result = last_failed_result(&text);
                *self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(text);
                result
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

/// `Main process exited, code=killed, status=9/KILL` → `sigkill`, da última linha assim, nos nomes do `exit` da
/// telemetria.
pub fn last_main_exit(journal: &str) -> Option<&'static str> {
    journal.lines().rev().find_map(|line| {
        let rest = &line[line.find("Main process exited, code=")? + "Main process exited, code=".len()..];
        let (how, status) = rest.split_once(", status=")?;
        let number: u32 = status.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        Some(match (how, number) {
            ("exited", 0) => "code_0",
            ("exited", 1) => "code_1",
            ("exited", _) => "code_other",
            (_, 9) => "sigkill",
            (_, 15) => "sigterm",
            (_, 11) => "sigsegv",
            (_, 6) => "sigabrt",
            _ => "signal_other",
        })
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
/// `update_state`: a pasta do estado da atualização (`<claude>/.hangar-update`). `trace`: até onde a subida da
/// última vida chegou (`hangar_boot::trace`), que explica também a que morreu antes do pronto.
pub fn record_previous(hangar_dir: &Path, update_state: &Path, previous: Option<&Previous>, pid: Option<u32>,
    trace: Option<&Trace>, errors: impl FnOnce() -> String) -> Vec<Value> {
    let now = now_secs();
    let panic = take_panic(hangar_dir);
    let _ = crate::PANIC_MARKER.set(hangar_dir.join(PANIC_FILE));
    let journal = SystemdJournal::default();
    let lines = previous_exit(hangar_dir, previous, pid, errors, &journal, now, || match crate::update::running_package() {
        Some(package) => update_run(update_state, &package.version, now),
        None => Ok(None),
    });
    let life = previous.map_or(pid, |previous| previous.pid);
    let seen = trace.filter(|trace| life == Some(trace.pid));
    remember_exits(&lines, panic_of(panic.as_ref(), life).as_deref(), exit_at(previous, now), seen, journal.exit());
    if let Some(trace) = trace.filter(|trace| died_starting(trace, life, now)) {
        remember_startup_death(trace, &journal, panic_of(panic.as_ref(), Some(trace.pid)));
    }
    lines
}

/// Até esta idade a vida que não chegou ao pronto ainda é a que acabou de cair: o systemd e o lançador religam em
/// minutos. Mais velha, é um arquivo esquecido por uma versão sem ele.
const STARTUP_DEATH_AGE: u64 = 3600;

/// A vida do arquivo da subida morreu antes do pronto: não marcou de pé, não gravou parada e não é a que a marca de
/// pé descreve.
fn died_starting(trace: &Trace, life: Option<u32>, now: u64) -> bool {
    let started = trace.started.as_deref().and_then(|at| DateTime::parse_from_rfc3339(at).ok()).and_then(|at| u64::try_from(at.timestamp()).ok());
    !trace.ready && !trace.stopped && life != Some(trace.pid) && started.is_some_and(|at| now.saturating_sub(at) < STARTUP_DEATH_AGE)
}

/// A queda na subida, com a causa do lançador ou do journal desde o nascimento dela e a etapa alcançada.
fn remember_startup_death(trace: &Trace, journal: &SystemdJournal, panic: Option<String>) {
    use hangar_telemetry::events::Code;
    let from_journal = journal.failed_result(trace.started.as_deref()).map(|result| hangar_restart_intent::journal_cause(&result));
    let cause = trace.cause.clone().or(from_journal);
    let (cause, panic_at) = crash_cause(cause.as_deref(), panic.as_deref());
    let at = trace.started.as_deref().and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    let mut extra = vec![("step", trace.step.clone())];
    extra.extend(journal.exit().map(str::to_owned).or_else(|| trace.exit.clone()).map(|exit| ("exit", exit)));
    extra.extend(panic_at.map(|site| ("panic_at", site)));
    extra.extend(trace.health_reply.clone().map(|reply| ("health_reply", reply)));
    PREVIOUS_EXITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Exit {
        kind: Code::fixed("crash"), cause: Code::known(cause, EXIT_CAUSES), report: Some(Report { code: "server_exit", cause, severity: Severity::Error, extra, at }),
    });
}

/// Quando a vida anterior saiu, para o registro de saúde: a parada gravada; sem ela, esta subida, que viu a saída.
/// O começo da vida, que o `quando` do diário usa na falta das duas, pode ser dias antes da queda.
fn exit_at(previous: Option<&Previous>, now: u64) -> Option<DateTime<chrono::FixedOffset>> {
    let secs = previous.and_then(|previous| previous.stop.as_ref()).and_then(|stop| stop.at).unwrap_or(now);
    DateTime::from_timestamp(i64::try_from(secs).ok()?, 0).map(|at| at.fixed_offset())
}

/// O lugar do último pânico de uma vida (`crate::panic_site`), gravado pelo gancho de pânico.
pub const PANIC_FILE: &str = "server-panic.json";

/// Lê e apaga o pânico gravado: o pid da vida que o gravou e o lugar.
fn take_panic(hangar_dir: &Path) -> Option<(u32, String)> {
    let path = hangar_dir.join(PANIC_FILE);
    let raw = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let value: Value = serde_json::from_slice(&raw).ok()?;
    Some((u32::try_from(value["pid"].as_u64()?).ok()?, value["at"].as_str()?.to_owned()))
}

/// O pânico só explica a vida `pid`.
fn panic_of(panic: Option<&(u32, String)>, pid: Option<u32>) -> Option<String> {
    panic.filter(|(of, _)| Some(*of) == pid).map(|(_, site)| site.clone())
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
    "serve_failed", "out_of_memory", "timeout", "signal", "exit_code", "core_dump", "watchdog", "resources", "start_limit_hit",
    "ctrl_c", "ctrl_break", "ctrl_close", "ctrl_logoff", "ctrl_shutdown", "panic"];

/// O registro de saúde de uma saída: código de `events::HEALTH`, causa fechada, chaves próprias do retrato e quando
/// a vida saiu.
struct Report {
    code: &'static str,
    cause: &'static str,
    severity: Severity,
    extra: Vec<(&'static str, String)>,
    at: Option<DateTime<chrono::FixedOffset>>,
}

struct Exit { kind: hangar_telemetry::events::Code, cause: hangar_telemetry::events::Code, report: Option<Report> }

/// A saída da vida anterior espera a telemetria, que só abre depois da subida.
static PREVIOUS_EXITS: std::sync::Mutex<Vec<Exit>> = std::sync::Mutex::new(Vec::new());

/// `seen`: o arquivo da subida da mesma vida; `exit`: a faixa do código de saída que o journal leu.
fn remember_exits(lines: &[Value], panic: Option<&str>, at: Option<DateTime<chrono::FixedOffset>>, seen: Option<&Trace>,
    exit: Option<&'static str>) {
    use hangar_telemetry::events::Code;
    let exits = lines.iter().filter(|line| line["evento"] == "hangar_server.saida").map(|line| {
        // O sinal chega como o tokio o nomeia (`SIGTERM`); as listas são minúsculas.
        let cause = line["causa"].as_str().map(str::to_ascii_lowercase);
        let report = match line["tipo"].as_str() {
            Some("crash") => Some(crash_report(cause.as_deref(), panic, at, seen, exit)),
            Some("requested") => stop_report(cause.as_deref().unwrap_or("none"), at),
            _ => None,
        };
        Exit { kind: Code::known(line["tipo"].as_str().unwrap_or_default(), EXIT_KINDS),
            cause: Code::known(cause.as_deref().unwrap_or("none"), EXIT_CAUSES), report }
    });
    PREVIOUS_EXITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).extend(exits);
}

/// A queda: sem causa no journal (o Windows não tem), vale a do lançador (`watchdog` quando ele encerrou o travado).
fn crash_report(cause: Option<&str>, panic: Option<&str>, at: Option<DateTime<chrono::FixedOffset>>, seen: Option<&Trace>,
    exit: Option<&'static str>) -> Report {
    let cause = cause.filter(|cause| *cause != "none").or_else(|| seen.and_then(|trace| trace.cause.as_deref()));
    let (cause, panic_at) = crash_cause(cause, panic);
    let mut extra: Vec<(&'static str, String)> = panic_at.map(|site| ("panic_at", site)).into_iter().collect();
    if let Some(trace) = seen {
        extra.push(("step", trace.step.clone()));
        extra.extend(trace.health_reply.clone().map(|reply| ("health_reply", reply)));
    }
    extra.extend(exit.map(str::to_owned).or_else(|| seen.and_then(|trace| trace.exit.clone())).map(|exit| ("exit", exit)));
    Report { code: "server_exit", cause, severity: Severity::Error, extra, at }
}

/// Parada pedida que o Hangar não pediu: sinal do sistema, fechamento do console ou o lançador fechando sem causa. O
/// reinício do próprio Hangar tem a marca de intenção e fica fora.
fn stop_report(cause: &str, at: Option<DateTime<chrono::FixedOffset>>) -> Option<Report> {
    use hangar_telemetry::events::{Code, STOP_CAUSES};
    if matches!(cause, "restart_only" | "dev_mode") { return None; }
    let signal = cause != "none" && STOP_CAUSES.contains(&cause);
    Some(Report { code: "server_stopped", cause: if signal { "system" } else { "unknown" }, severity: Severity::Warn,
        extra: vec![("stop_cause", Code::known(cause, STOP_CAUSES).as_str().to_owned())], at })
}

/// `server_exit` da vida anterior, uma vez: a lista se esvazia ao contar. A queda e a parada de fora também viram
/// registro de saúde, com a hora em que a vida saiu.
pub fn count_previous_exits(telemetry: &hangar_telemetry::Telemetry) {
    use hangar_telemetry::events::{Dims, Event};
    let exits = std::mem::take(&mut *PREVIOUS_EXITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    for Exit { kind, cause, report } in exits {
        telemetry.count(Event::ServerExit, Dims::new().with("kind", kind).with("cause", cause), 1);
        if let Some(Report { code, cause, severity, extra, at }) = report {
            crate::telemetry_hooks::report_health(code, cause, severity, None, extra, at);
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
        let panic = take_panic(dir.path());
        assert_eq!(panic_of(panic.as_ref(), Some(7)).as_deref(), Some("crates.x:1"));
        assert_eq!(take_panic(dir.path()), None, "uma vez");
        assert_eq!(panic_of(panic.as_ref(), Some(8)), None, "pânico de outra vida");
        assert!(!dir.path().join(PANIC_FILE).exists());
    }

    #[test]
    fn telemetry_the_journal_exit_line_falls_in_the_exit_names() {
        let journal = "hangar-backend.service: Main process exited, code=exited, status=1/FAILURE\n\
            hangar-backend.service: Main process exited, code=killed, status=9/KILL\n";
        assert_eq!(last_main_exit(journal), Some("sigkill"));
        assert_eq!(last_main_exit("x: Main process exited, code=dumped, status=6/ABRT"), Some("sigabrt"));
        assert_eq!(last_main_exit("x: Main process exited, code=exited, status=101/n"), Some("code_other"));
        assert_eq!(last_main_exit("Started hangar-backend.service."), None);
    }

    fn trace(pid: u32, step: &str) -> Trace { Trace { pid, step: step.into(), ..Trace::default() } }

    /// O lançador do Windows encerrou o travado: sem causa no journal, a queda sai `watchdog` com a etapa e a resposta.
    #[test]
    fn telemetry_a_crash_carries_how_far_the_life_got_and_what_the_launcher_saw() {
        let seen = Trace { cause: Some("watchdog".into()), health_reply: Some("timeout".into()), exit: Some("code_1".into()), ..trace(7, "harness") };
        let report = crash_report(None, None, None, Some(&seen), None);
        assert_eq!((report.code, report.cause), ("server_exit", "watchdog"));
        assert_eq!(report.extra, [("step", "harness".to_owned()), ("health_reply", "timeout".to_owned()), ("exit", "code_1".to_owned())]);
        let report = crash_report(Some("out_of_memory"), None, None, Some(&seen), Some("sigkill"));
        assert_eq!(report.cause, "out_of_memory", "a causa do journal vence a do lançador");
        assert_eq!(report.extra.last(), Some(&("exit", "sigkill".to_owned())));
        for (key, value) in &report.extra {
            assert_eq!(hangar_telemetry::events::closed(hangar_telemetry::events::CONTEXT, key, value).as_deref(), Some(value.as_str()), "{key}");
        }
    }

    #[test]
    fn telemetry_a_stop_the_hangar_did_not_ask_for_says_who_stopped() {
        let cause = |cause| stop_report(cause, None).map(|report| (report.code, report.cause, report.extra[0].1.clone()));
        assert_eq!(cause("sigterm"), Some(("server_stopped", "system", "sigterm".to_owned())));
        assert_eq!(cause("ctrl_shutdown"), Some(("server_stopped", "system", "ctrl_shutdown".to_owned())));
        assert_eq!(cause("desconhecida"), Some(("server_stopped", "unknown", "other".to_owned())));
        assert_eq!(cause("none"), Some(("server_stopped", "unknown", "none".to_owned())));
        assert_eq!(cause("restart_only"), None, "o reinício do Hangar tem a marca");
    }

    #[test]
    fn telemetry_only_a_recent_life_that_never_got_ready_died_starting() {
        let now = 1_800_000_000;
        let at = |secs: u64| DateTime::from_timestamp(secs as i64, 0).unwrap().to_rfc3339();
        let starting = Trace { started: Some(at(now - 30)), ..trace(9, "listen") };
        assert!(died_starting(&starting, Some(8), now));
        assert!(!died_starting(&starting, Some(9), now), "a marca de pé já descreve essa vida");
        assert!(!died_starting(&Trace { ready: true, ..starting.clone() }, None, now));
        assert!(!died_starting(&Trace { stopped: true, ..starting.clone() }, None, now), "parada pedida antes do pronto");
        assert!(!died_starting(&Trace { started: Some(at(now - 7200)), ..starting }, None, now), "arquivo esquecido");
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
