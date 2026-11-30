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
    /// Gravados pelo lançador: o código de saída em faixa, a causa que ele decidiu (`watchdog`) e a resposta da saúde
    /// na rodada que o fez encerrar.
    pub exit: Option<String>,
    pub cause: Option<String>,
    pub health_reply: Option<String>,
}

/// Começo desta vida: devolve a anterior (de outro pid) e grava esta em `start`. `alive(pid, nascimento)`: a vida do
/// arquivo ainda está de pé; aí o arquivo é dela e fica.
/// A anterior fica guardada em `previous`, uma só, para o relatório de diagnóstico ler depois desta subida.
pub fn start(dir: &Path, pid: u32, birth: Option<f64>, now: &str, alive: impl Fn(u32, f64) -> bool) -> std::io::Result<Option<Trace>> {
    // O pid sozinho não diz que é esta vida: reaproveitado depois de um reboot, o nascimento é outro.
    let this_life = |value: &Value| value.get("pid").and_then(Value::as_u64) == Some(u64::from(pid))
        && value.get("birth").and_then(Value::as_f64) == birth;
    let raw = raw(dir).filter(|value| !this_life(value));
    let previous = raw.as_ref().and_then(parse);
    if previous.as_ref().is_some_and(|trace| trace.birth.is_some_and(|birth| alive(trace.pid, birth))) { return Ok(None); }
    let kept = raw.map(|mut value| { if let Some(map) = value.as_object_mut() { map.remove("previous"); } value });
    write(dir, &json!({"pid": pid, "birth": birth, "started": now, "step": "start", "previous": kept}))?;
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
            stopped: false, exit: Some("sigabrt".into()), cause: Some("watchdog".into()), health_reply: Some("timeout".into()) },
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
    }
}
