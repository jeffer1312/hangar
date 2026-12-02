//! Até onde a subida desta vida chegou e o que o lançador viu dela de fora, para a subida seguinte dizer por que a
//! vida anterior parou: a marca de pé (`life`) só existe depois do pronto, e o código de saída e o travamento só o
//! lançador do Windows enxerga.
use std::io::Write;
use std::path::Path;

use serde_json::{json, Map, Value};

pub const FILE: &str = "server-boot.json";

/// A vida anterior como o arquivo a deixou.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trace {
    pub pid: u32,
    pub birth: Option<f64>,
    /// Quando o processo nasceu (ISO).
    pub started: Option<String>,
    /// A última etapa da subida que terminou; `start` antes de qualquer uma.
    pub step: String,
    /// A marca de pé foi gravada: a saída depois disso é da `life`.
    pub ready: bool,
    /// A parada foi pedida e gravada.
    pub stopped: bool,
    /// Gravados pelo lançador: o código de saída em faixa, a causa que ele decidiu (`watchdog`, `signal`,
    /// `exit_code`) e a resposta da saúde na rodada que o fez encerrar.
    pub exit: Option<String>,
    pub cause: Option<String>,
    pub health_reply: Option<String>,
    /// Hora do boot do SO quando esta vida nasceu (segundos desde a época Unix): mudança entre vidas prova reboot.
    pub boot_time: Option<u64>,
    /// Pid do `hangar-launcher` que supervisionou esta vida, quando lançada por ele.
    pub launcher_pid: Option<u32>,
}

/// Começo desta vida: devolve a anterior (de outro pid) e grava esta em `start`. `alive(pid, nascimento)`: a vida do
/// arquivo ainda está de pé; aí o arquivo é dela e fica.
/// A anterior fica guardada em `previous`, uma só, para o relatório de diagnóstico ler depois desta subida.
pub fn start(dir: &Path, pid: u32, birth: Option<f64>, now: &str, alive: impl Fn(u32, f64) -> bool) -> std::io::Result<Option<Trace>> {
    start_with(dir, pid, birth, now, None, None, alive)
}

/// Como `start`, anotando também o boot do SO e o pid do lançador que supervisiona esta vida.
pub fn start_with(dir: &Path, pid: u32, birth: Option<f64>, now: &str, boot_time: Option<u64>, launcher_pid: Option<u32>,
    alive: impl Fn(u32, f64) -> bool) -> std::io::Result<Option<Trace>> {
    // O pid sozinho não diz que é esta vida: reaproveitado depois de um reboot, o nascimento é outro.
    let this_life = |value: &Value| value.get("pid").and_then(Value::as_u64) == Some(u64::from(pid))
        && value.get("birth").and_then(Value::as_f64) == birth;
    let raw = raw(dir).filter(|value| !this_life(value));
    let previous = raw.as_ref().and_then(parse);
    if previous.as_ref().is_some_and(|trace| trace.birth.is_some_and(|birth| alive(trace.pid, birth))) { return Ok(None); }
    let kept = raw.map(|mut value| { if let Some(map) = value.as_object_mut() { map.remove("previous"); } value });
    let mut record = json!({"pid": pid, "birth": birth, "started": now, "step": "start", "previous": kept});
    if let Some(map) = record.as_object_mut() {
        if let Some(boot) = boot_time.filter(|&t| t > 0) { map.insert("boot_time".into(), json!(boot)); }
        if let Some(launcher) = launcher_pid { map.insert("launcher_pid".into(), json!(launcher)); }
    }
    write(dir, &record)?;
    Ok(previous)
}

/// A etapa `step` terminou nesta vida.
pub fn reach(dir: &Path, pid: u32, step: &str) -> std::io::Result<()> { update(dir, pid, |map| { map.insert("step".into(), json!(step)); }) }

pub fn ready(dir: &Path, pid: u32) -> std::io::Result<()> { update(dir, pid, |map| { map.insert("ready".into(), json!(true)); }) }

pub fn stopped(dir: &Path, pid: u32) -> std::io::Result<()> { update(dir, pid, |map| { map.insert("stopped".into(), json!(true)); }) }

/// O lançador viu a vida `pid` de fora: só os campos dados mudam.
pub fn outside(dir: &Path, pid: u32, exit: Option<&str>, cause: Option<&str>, health_reply: Option<&str>) -> std::io::Result<()> {
    update(dir, pid, |map| {
        for (key, value) in [("exit", exit), ("cause", cause), ("health_reply", health_reply)] {
            if let Some(value) = value { map.insert(key.into(), json!(value)); }
        }
    })
}

/// Só a vida do arquivo é alterada: a de outro pid fica como está.
fn update(dir: &Path, pid: u32, change: impl FnOnce(&mut Map<String, Value>)) -> std::io::Result<()> {
    let Some(Value::Object(mut map)) = raw(dir) else { return Ok(()) };
    if map.get("pid").and_then(Value::as_u64) != Some(u64::from(pid)) { return Ok(()); }
    change(&mut map);
    write(dir, &Value::Object(map))
}

fn raw(dir: &Path) -> Option<Value> { serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok() }

pub fn read(dir: &Path) -> Option<Trace> { parse(&raw(dir)?) }

/// A vida anterior que a subida desta guardou.
pub fn read_previous(dir: &Path) -> Option<Trace> { parse(raw(dir)?.get("previous")?) }

fn parse(value: &Value) -> Option<Trace> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let yes = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
    Some(Trace {
        pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?,
        birth: value.get("birth").and_then(Value::as_f64),
        started: text("started"),
        step: text("step").unwrap_or_else(|| "start".to_owned()),
        ready: yes("ready"),
        stopped: yes("stopped"),
        exit: text("exit"),
        cause: text("cause"),
        health_reply: text("health_reply"),
        boot_time: value.get("boot_time").and_then(Value::as_u64).filter(|&t| t > 0),
        launcher_pid: value.get("launcher_pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()),
    })
}

fn write(dir: &Path, value: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(value.to_string().as_bytes())?;
    file.persist(dir.join(FILE)).map_err(|e| e.error)?;
    Ok(())
}

/// A faixa do código de saída de um processo no Windows, nos nomes do `exit` da telemetria: violação de acesso e
/// estouro de pilha saem `sigsegv`, a parada rápida do `abort` (o pânico com `panic=abort`) sai `sigabrt`.
pub fn windows_exit(code: i32) -> &'static str {
    match code as u32 {
        0 => "code_0",
        1 => "code_1",
        0xC000_0005 | 0xC000_00FD => "sigsegv",
        0xC000_0409 => "sigabrt",
        _ => "code_other",
    }
}

/// Causa fechada (`events::HEALTH` de `server_exit`) correspondente a uma saída não-pedida no Windows.
pub fn windows_exit_cause(code: i32) -> &'static str {
    match code as u32 {
        0xC000_0005 | 0xC000_00FD | 0xC000_0409 => "signal",
        _ => "exit_code",
    }
}

/// Códigos de encerramento que o próprio Windows aplica a processos de console no shutdown/logoff/fechamento:
/// `0x40010004` (`DBG_TERMINATE_PROCESS` do CSRSS) e `0xC000013A` (`STATUS_CONTROL_C_EXIT`).
pub fn windows_console_stop(code: Option<i32>) -> Option<&'static str> {
    match code.map(|c| c as u32) {
        Some(0x4001_0004) => Some("ctrl_shutdown"),
        Some(0xC000_013A) => Some("ctrl_close"),
        _ => None,
    }
}

/// Causa fechada derivada do nome do `exit` gravado no `server-boot.json` ou lido do journal.
pub fn exit_cause_from_name(exit: &str) -> Option<&'static str> {
    match exit {
        "sigsegv" | "sigabrt" | "sigkill" | "sigterm" | "signal_other" => Some("signal"),
        "code_1" | "code_other" => Some("exit_code"),
        _ => None,
    }
}

/// Folga de 60 s no boot do SO (mesma de `restore.rs`): no Windows `boot_time` deriva de "agora − uptime"
/// e oscila com ajustes de relógio/NTP.
const BOOT_SLACK_S: u64 = 60;

/// A máquina reiniciou entre a vida anterior e esta subida.
pub fn os_rebooted(previous_boot: Option<u64>, current_boot: Option<u64>) -> bool {
    match (previous_boot.filter(|&t| t > 0), current_boot.filter(|&t| t > 0)) {
        (Some(before), Some(now)) => now > before.saturating_add(BOOT_SLACK_S),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_life_reads_how_far_the_previous_got_and_what_the_launcher_saw() {
        let dir = tempfile::tempdir().unwrap();
        let dead = |_: u32, _: f64| false;
        assert_eq!(start(dir.path(), 10, Some(1.0), "t0", dead).unwrap(), None, "sem arquivo, sem vida anterior");
        reach(dir.path(), 10, "listen").unwrap();
        reach(dir.path(), 99, "harness").unwrap();
        outside(dir.path(), 10, Some("sigabrt"), None, None).unwrap();
        outside(dir.path(), 10, None, Some("watchdog"), Some("timeout")).unwrap();
        let previous = start(dir.path(), 11, Some(2.0), "t1", dead).unwrap().unwrap();
        assert_eq!(previous, Trace { pid: 10, birth: Some(1.0), started: Some("t0".into()), step: "listen".into(), ready: false,
            stopped: false, exit: Some("sigabrt".into()), cause: Some("watchdog".into()), health_reply: Some("timeout".into()),
            boot_time: None, launcher_pid: None },
            "a etapa de outro pid não conta e o lançador só acrescenta");
        assert_eq!(read(dir.path()).unwrap().step, "start");
        assert_eq!(read_previous(dir.path()), Some(previous), "a anterior fica para o relatório");
        ready(dir.path(), 11).unwrap();
        stopped(dir.path(), 11).unwrap();
        let mine = read(dir.path()).unwrap();
        assert!(mine.ready && mine.stopped);
    }

    /// O pid volta a ser usado (reboot, religada rápida no Windows): outra hora de nascimento é outra vida.
    #[test]
    fn a_reused_pid_with_another_birth_is_the_previous_life() {
        let dir = tempfile::tempdir().unwrap();
        start(dir.path(), 10, Some(1.0), "t0", |_, _| false).unwrap();
        reach(dir.path(), 10, "harness").unwrap();
        let previous = start(dir.path(), 10, Some(5.0), "t1", |_, _| false).unwrap();
        assert_eq!(previous.map(|trace| (trace.birth, trace.step)), Some((Some(1.0), "harness".to_owned())));
    }

    #[test]
    fn a_life_still_alive_keeps_its_file() {
        let dir = tempfile::tempdir().unwrap();
        start(dir.path(), 10, Some(1.0), "t0", |_, _| false).unwrap();
        assert_eq!(start(dir.path(), 11, None, "t1", |pid, birth| pid == 10 && birth == 1.0).unwrap(), None);
        assert_eq!(read(dir.path()).unwrap().pid, 10);
    }

    #[test]
    fn windows_exit_codes_fall_in_the_telemetry_names() {
        assert_eq!(windows_exit(0), "code_0");
        assert_eq!(windows_exit(0xC000_0409_u32 as i32), "sigabrt");
        assert_eq!(windows_exit(0xC000_0005_u32 as i32), "sigsegv");
        assert_eq!(windows_exit(-1), "code_other");
        assert_eq!(windows_exit_cause(0xC000_0005_u32 as i32), "signal");
        assert_eq!(windows_exit_cause(0xC000_0409_u32 as i32), "signal");
        assert_eq!(windows_exit_cause(1), "exit_code");
        assert_eq!(windows_exit_cause(-1), "exit_code");
        assert_eq!(windows_console_stop(Some(0x4001_0004_u32 as i32)), Some("ctrl_shutdown"));
        assert_eq!(windows_console_stop(Some(0xC000_013A_u32 as i32)), Some("ctrl_close"));
        assert_eq!(windows_console_stop(Some(0xC000_0005_u32 as i32)), None);
        assert_eq!(windows_console_stop(Some(1)), None);
        assert_eq!(exit_cause_from_name("sigsegv"), Some("signal"));
        assert_eq!(exit_cause_from_name("sigabrt"), Some("signal"));
        assert_eq!(exit_cause_from_name("code_1"), Some("exit_code"));
        assert_eq!(exit_cause_from_name("code_other"), Some("exit_code"));
        assert_eq!(exit_cause_from_name("code_0"), None);
        assert_eq!(exit_cause_from_name("none"), None);
    }

    #[test]
    fn boot_time_and_launcher_pid_round_trip_and_detect_os_reboot() {
        let dir = tempfile::tempdir().unwrap();
        let dead = |_: u32, _: f64| false;
        assert_eq!(start_with(dir.path(), 10, Some(1.0), "t0", Some(1_700_000_000), Some(77), dead).unwrap(), None);
        let prev = start_with(dir.path(), 11, Some(2.0), "t1", Some(1_700_000_500), Some(88), dead).unwrap().unwrap();
        assert_eq!(prev.boot_time, Some(1_700_000_000));
        assert_eq!(prev.launcher_pid, Some(77));
        assert!(os_rebooted(prev.boot_time, Some(1_700_000_500)), "boot_time avançou 500s: SO reiniciou");
        assert!(!os_rebooted(prev.boot_time, Some(1_700_000_055)), "variação dentro da folga de 60s não é reboot");
        assert!(!os_rebooted(None, Some(1_700_000_500)), "sem boot_time anterior não afirma reboot");
    }
}
