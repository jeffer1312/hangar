//! A cota da conta pelo `/usage` do próprio `agy` (`agy -p /usage --output-format json`): resposta local do CLI,
//! sem turno do modelo e sem cota gasta. Roda só a pedido (tela de contas, Atualizar, fim de turno do `agy acp`),
//! nunca por relógio: os Termos permitem o `agy` sem modificação em modo headless chamado por outro programa, e o
//! que o fórum desaconselha é consulta periódica sem ninguém usando. Grava no arquivo da statusline (`quota::record`).
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::Account;
use crate::env::ProcessEnv;

const ARGS: [&str; 4] = ["-p", "/usage", "--output-format", "json"];
const LIMIT: Duration = Duration::from_secs(20);
/// Leitura mais nova que isto serve a quem pede de novo: telas e sessões que pedem juntas viram uma chamada.
pub const REUSE_S: f64 = 60.0;
/// Uma chamada por vez na máquina; guarda quando a última falhou, para a falha também valer por `REUSE_S`: sem
/// login ou sem resposta, cada tela e cada turno chamariam o `agy` de novo.
static RUNNING: Mutex<f64> = Mutex::new(f64::NEG_INFINITY);

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A leitura guardada (ou a última falha) tem menos de `REUSE_S`.
    Fresh,
    Recorded,
    SignedOut,
    Failed(&'static str, String),
}

/// A cota guardada pede leitura nova: sem arquivo, ilegível ou mais velha que `REUSE_S`.
pub fn stale(path: &Path, now: f64) -> bool {
    !matches!(crate::quota::read(path), Ok(Some(saved))
        if saved["seen"].as_f64().is_some_and(|seen| seen <= now && now - seen < REUSE_S))
}

/// Roda o `/usage` numa pasta neutra e grava a cota de `account`; `force` (o Atualizar) ignora a leitura recente.
pub fn refresh(program: &Path, account: &Account, home: &Path, env: &ProcessEnv, force: bool, now: f64) -> Outcome {
    let mut failed_at = RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = account.quota_path(home);
    if !force && (!stale(&path, now) || now - *failed_at < REUSE_S) { return Outcome::Fresh; }
    let outcome = attempt(program, &path, env, now);
    *failed_at = if outcome == Outcome::Recorded { f64::NEG_INFINITY } else { now };
    outcome
}

fn attempt(program: &Path, path: &Path, env: &ProcessEnv, now: f64) -> Outcome {
    let (ok, text) = match crate::probe::run(program, &std::env::temp_dir(), env, &ARGS, LIMIT) {
        Ok(Some(done)) => done,
        Ok(None) => return Outcome::Failed("agy_usage_timeout", String::new()),
        Err(error) => return Outcome::Failed("agy_usage_spawn_failed", error.to_string()),
    };
    let quota = match if ok { parse(&text) } else { Err("o agy saiu com erro") } {
        Ok(quota) => quota,
        Err(_) if text.to_lowercase().contains(crate::probe::SIGNED_OUT) => return Outcome::SignedOut,
        Err(reason) => return Outcome::Failed("agy_usage_unreadable", format!("{reason}: {}", text.chars().take(200).collect::<String>())),
    };
    match crate::quota::record(&json!({"quota": quota}), path, now) {
        Ok(_) => Outcome::Recorded,
        Err(error) => Outcome::Failed("agy_usage_write_failed", error.to_string()),
    }
}

/// As janelas da linha JSON da saída (o resto é log do CLI), pelo mesmo id que a statusline usa (`gemini-5h`).
pub fn parse(text: &str) -> Result<Map<String, Value>, &'static str> {
    let value: Value = text.lines().filter(|line| line.trim_start().starts_with('{'))
        .find_map(|line| serde_json::from_str::<Value>(line).ok().filter(|v| v.get("command").is_some()))
        .ok_or("a saída do /usage não tem o JSON do comando")?;
    let groups = value.pointer("/command/data/groups").and_then(Value::as_array).ok_or("o /usage não trouxe grupos")?;
    let quota: Map<String, Value> = groups.iter().filter_map(|group| group["buckets"].as_array()).flatten()
        .filter_map(|bucket| Some((bucket["id"].as_str()?.to_owned(), bucket.clone())))
        .collect();
    if quota.is_empty() { return Err("o /usage não trouxe janelas") }
    Ok(quota)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/agy-usage.json");
    /// 2026-11-24T12:00:00Z, antes de toda renovação da fixture.
    const NOW: f64 = 1_795_521_600.0;

    #[test]
    fn the_usage_output_keeps_the_status_line_bucket_ids() {
        let quota = parse(&format!("log do cli\n{FIXTURE}")).unwrap();
        let mut ids: Vec<&str> = quota.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["3p-5h", "3p-weekly", "gemini-5h", "gemini-weekly"]);
        assert_eq!(quota["gemini-weekly"]["reset_time"], "2026-12-01T02:29:43Z");
    }

    #[test]
    fn output_without_the_command_json_is_an_error() {
        assert!(parse("Error: Please sign in").is_err());
        assert!(parse("{\"status\":\"SUCCESS\"}").is_err());
    }

    #[test]
    fn a_recorded_usage_becomes_the_same_windows_as_the_status_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::quota::FILE);
        crate::quota::record(&json!({"quota": parse(FIXTURE).unwrap()}), &path, NOW).unwrap();
        let windows = crate::quota::windows(&crate::quota::read(&path).unwrap().unwrap(), NOW);
        let labels: Vec<&str> = windows.iter().map(|w| w["rotulo"].as_str().unwrap()).collect();
        assert_eq!(labels, ["5h", "7d", "Claude/GPT 5h", "Claude/GPT 7d"]);
        assert!((windows[1]["pct"].as_f64().unwrap() - 2.716).abs() < 0.01, "{}", windows[1]["pct"]);
    }

    #[test]
    fn a_reading_younger_than_a_minute_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::quota::FILE);
        assert!(stale(&path, NOW), "sem leitura");
        crate::quota::record(&json!({"quota": parse(FIXTURE).unwrap()}), &path, NOW).unwrap();
        assert!(!stale(&path, NOW + REUSE_S - 1.0));
        assert!(stale(&path, NOW + REUSE_S));
        std::fs::write(&path, "[1,2").unwrap();
        assert!(stale(&path, NOW), "arquivo ilegível é relido");
    }

    /// Um `agy` falso que conta as chamadas: a segunda dentro do minuto não roda o binário, o Atualizar roda.
    #[cfg(unix)]
    #[test]
    fn refresh_runs_agy_once_per_minute_unless_forced() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let account = Account::default();
        std::fs::create_dir_all(account.data_dir(home.path())).unwrap();
        let calls = home.path().join("calls");
        let output = home.path().join("usage.json");
        std::fs::write(&output, FIXTURE).unwrap();
        let program = home.path().join("agy");
        std::fs::write(&program, format!("#!/bin/sh\necho x >> '{}'\ncat '{}'\n", calls.display(), output.display())).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = ProcessEnv::default();
        let count = || std::fs::read_to_string(&calls).map_or(0, |text| text.lines().count());
        assert_eq!(refresh(&program, &account, home.path(), &env, false, NOW), Outcome::Recorded);
        assert_eq!(refresh(&program, &account, home.path(), &env, false, NOW + 30.0), Outcome::Fresh);
        assert_eq!(count(), 1);
        assert_eq!(refresh(&program, &account, home.path(), &env, true, NOW + 31.0), Outcome::Recorded);
        assert_eq!(count(), 2);
        std::fs::write(&output, "Error: Please sign in to continue").unwrap();
        assert_eq!(refresh(&program, &account, home.path(), &env, true, NOW + 32.0), Outcome::SignedOut);
        std::fs::remove_file(account.quota_path(home.path())).unwrap();
        assert_eq!(refresh(&program, &account, home.path(), &env, false, NOW + 40.0), Outcome::Fresh, "a falha também vale um minuto");
        assert_eq!(count(), 3);
    }
}
