//! A cota da conta pelo `/usage` do próprio `agy` (`agy -p /usage --output-format json`): resposta local do CLI,
//! sem turno do modelo e sem cota gasta. Roda só a pedido (Atualizar, fim de turno do `agy acp`, troca por limite),
//! nunca por relógio: os Termos permitem o `agy` sem modificação em modo headless chamado por outro programa, e o
//! que o fórum desaconselha é consulta periódica sem ninguém usando. Grava no arquivo da statusline (`quota::record`).
use std::collections::HashMap;
use std::ops::Not;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::Account;
use crate::env::ProcessEnv;

const ARGS: [&str; 4] = ["-p", "/usage", "--output-format", "json"];
const LIMIT: Duration = Duration::from_secs(20);
/// Leitura mais nova que isto serve a quem pede de novo: telas e sessões que pedem juntas viram uma chamada.
pub const REUSE_S: f64 = 60.0;
/// Uma chamada por vez em cada conta (pelo arquivo de cota dela); guarda quando a última falhou, para a falha também
/// valer por `REUSE_S`: sem login ou sem resposta, cada tela e cada turno chamariam o `agy` de novo. A falha de uma
/// conta não segura a leitura das outras.
static RUNNING: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<f64>>>>> = LazyLock::new(Default::default);

fn slot(path: &Path) -> Arc<Mutex<f64>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(path.to_owned()).or_insert_with(|| Arc::new(Mutex::new(f64::NEG_INFINITY))).clone()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A leitura guardada (ou a última falha) tem menos de `REUSE_S`.
    Fresh,
    Recorded,
    SignedOut,
    Failed(&'static str, String),
}

/// O Atualizar que pede as duas rotas (cotas e credenciais) num toque vira uma chamada só.
const FORCED_REUSE_S: f64 = 5.0;

/// A cota guardada pede leitura nova: sem arquivo, ilegível ou mais velha que `REUSE_S`.
pub fn stale(path: &Path, now: f64) -> bool { younger_than(path, now, REUSE_S).not() }

fn younger_than(path: &Path, now: f64, limit: f64) -> bool {
    matches!(crate::quota::read(path), Ok(Some(saved))
        if saved["seen"].as_f64().is_some_and(|seen| seen <= now && now - seen < limit))
}

/// Roda o `/usage` numa pasta neutra e grava a cota de `account`. `force` (o Atualizar) ignora a leitura recente e
/// espera a vez; sem ele, uma leitura já em curso basta e quem pede volta na hora.
pub fn refresh(program: &Path, account: &Account, home: &Path, env: &ProcessEnv, force: bool, now: impl Fn() -> f64) -> Outcome {
    let path = account.quota_path(home);
    let slot = slot(&path);
    let mut failed_at = match slot.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) if !force => return Outcome::Fresh,
        Err(std::sync::TryLockError::WouldBlock) => slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
    };
    let at = now();
    let reused = if force { younger_than(&path, at, FORCED_REUSE_S) } else { !stale(&path, at) || at - *failed_at < REUSE_S };
    if reused { return Outcome::Fresh; }
    let outcome = attempt(program, &path, env, &now);
    *failed_at = if outcome == Outcome::Recorded { f64::NEG_INFINITY } else { now() };
    outcome
}

fn attempt(program: &Path, path: &Path, env: &ProcessEnv, now: &impl Fn() -> f64) -> Outcome {
    // Antes do mínimo do Hangar o `-p "/usage"` não é garantido como resposta local: viraria pedido ao modelo.
    match crate::probe::version(program, &std::env::temp_dir(), env, LIMIT) {
        Ok(Some(version)) if version >= crate::version::MIN => {}
        Ok(Some(_)) => return Outcome::Failed("agy_usage_old_version", String::new()),
        Ok(None) => return Outcome::Failed("agy_usage_version_unknown", String::new()),
        Err(error) => return Outcome::Failed("agy_usage_spawn_failed", error.to_string()),
    }
    let asked_at = now();
    let (ok, text) = match crate::probe::run(program, &std::env::temp_dir(), env, &ARGS, LIMIT) {
        Ok(Some(done)) => done,
        Ok(None) => return Outcome::Failed("agy_usage_timeout", String::new()),
        Err(error) => return Outcome::Failed("agy_usage_spawn_failed", error.to_string()),
    };
    let quota = match if ok { parse(&text) } else { Err("o agy saiu com erro") } {
        Ok(quota) => quota,
        Err(_) if crate::probe::signed_out(&text) => return forget_old_quota(path, asked_at),
        // A saída crua pode trazer o e-mail da conta: ao log vai só o tamanho.
        Err(reason) => return Outcome::Failed("agy_usage_unreadable", format!("{reason} ({} caracteres)", text.chars().count())),
    };
    match crate::quota::record(&json!({"quota": quota}), path, now()) {
        Ok(_) => Outcome::Recorded,
        Err(error) => Outcome::Failed("agy_usage_write_failed", error.to_string()),
    }
}

/// A cota guardada antes da consulta é de um login que a conta não tem mais; a gravada depois (a statusline de uma
/// sessão que acabou de entrar) fica.
fn forget_old_quota(path: &Path, asked_at: f64) -> Outcome {
    let older = match crate::quota::read(path) {
        Ok(Some(saved)) => saved["seen"].as_f64().is_none_or(|seen| seen < asked_at),
        Ok(None) => false,
        Err(_) => true,
    };
    if !older { return Outcome::SignedOut }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Outcome::Failed("agy_quota_forget_failed", error.to_string()),
        _ => Outcome::SignedOut,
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
    /// Instante fixo, antes de toda renovação das janelas da fixture.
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
        let home = tempfile::tempdir().unwrap();
        let account = Account::default();
        std::fs::create_dir_all(account.data_dir(home.path())).unwrap();
        let calls = home.path().join("calls");
        let output = home.path().join("usage.json");
        std::fs::write(&output, FIXTURE).unwrap();
        let program = home.path().join("agy");
        let version = home.path().join("version");
        std::fs::write(&version, "1.5.19").unwrap();
        // Gravado por `install`: escrito aqui, um filho de outro teste herdaria o descritor e o exec daria ETXTBSY.
        hangar_core::terminal_process::write_test_executable(&program, format!("#!/bin/sh\nif [ \"$1\" = --version ]; then cat '{}'; exit 0; fi\necho x >> '{}'\ncat '{}'\n",
            version.display(), calls.display(), output.display()));
        let env = ProcessEnv::default();
        let count = || std::fs::read_to_string(&calls).map_or(0, |text| text.lines().count());
        let at = |t: f64| move || NOW + t;
        assert_eq!(refresh(&program, &account, home.path(), &env, false, at(0.0)), Outcome::Recorded);
        assert_eq!(refresh(&program, &account, home.path(), &env, false, at(30.0)), Outcome::Fresh);
        assert_eq!(count(), 1);
        assert_eq!(refresh(&program, &account, home.path(), &env, true, at(31.0)), Outcome::Recorded);
        assert_eq!(count(), 2);
        std::fs::write(&output, "Error: Please sign in to continue").unwrap();
        assert_eq!(refresh(&program, &account, home.path(), &env, true, at(32.0)), Outcome::SignedOut);
        assert!(!account.quota_path(home.path()).exists(), "a cota do login que saiu não fica na tela");
        assert_eq!(refresh(&program, &account, home.path(), &env, false, at(40.0)), Outcome::Fresh, "a falha também vale um minuto");
        assert_eq!(count(), 3);
        std::fs::write(&version, "1.4.0").unwrap();
        assert_eq!(refresh(&program, &account, home.path(), &env, true, at(41.0)), Outcome::Failed("agy_usage_old_version", String::new()));
        assert_eq!(count(), 3, "agy antigo não recebe o /usage");
    }

    /// A conta sem login falha; a outra, lida logo depois, roda o `agy` e grava a cota dela, não a da primeira.
    #[cfg(unix)]
    #[test]
    fn a_failure_in_one_account_does_not_hold_the_reading_of_another() {
        let home = tempfile::tempdir().unwrap();
        let first = Account::default();
        let second = Account::extra(home.path().join(".antigravity-outra"));
        for account in [&first, &second] { std::fs::create_dir_all(account.data_dir(home.path())).unwrap(); }
        let output = home.path().join("usage.json");
        std::fs::write(&output, "Error: Please sign in to continue").unwrap();
        let program = home.path().join("agy");
        // Gravado por `install`: escrito aqui, um filho de outro teste herdaria o descritor e o exec daria ETXTBSY.
        hangar_core::terminal_process::write_test_executable(&program, format!("#!/bin/sh\nif [ \"$1\" = --version ]; then echo 1.5.19; exit 0; fi\ncat '{}'\n", output.display()));
        let env = ProcessEnv::default();
        assert_eq!(refresh(&program, &first, home.path(), &env, false, || NOW), Outcome::SignedOut);
        std::fs::write(&output, FIXTURE).unwrap();
        assert_eq!(refresh(&program, &second, home.path(), &env, false, || NOW + 1.0), Outcome::Recorded);
        assert!(crate::quota::read(&second.quota_path(home.path())).unwrap().is_some());
        assert!(crate::quota::read(&first.quota_path(home.path())).unwrap().is_none(), "a cota lida é só da segunda");
    }

    /// Sem login, a cota guardada antes da consulta some; a gravada depois dela (a statusline de quem acabou de entrar) fica.
    #[cfg(unix)]
    #[test]
    fn signed_out_forgets_only_the_quota_saved_before_the_question() {
        let home = tempfile::tempdir().unwrap();
        let account = Account::default();
        std::fs::create_dir_all(account.data_dir(home.path())).unwrap();
        let program = home.path().join("agy");
        // Gravado por `install`: escrito aqui, um filho de outro teste herdaria o descritor e o exec daria ETXTBSY.
        hangar_core::terminal_process::write_test_executable(&program, "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 1.5.19; exit 0; fi\necho 'Error: Please sign in to continue'\n");
        let env = ProcessEnv::default();
        let path = account.quota_path(home.path());
        let quota = json!({"quota": parse(FIXTURE).unwrap()});
        crate::quota::record(&quota, &path, NOW + 100.0).unwrap();
        assert_eq!(refresh(&program, &account, home.path(), &env, true, || NOW), Outcome::SignedOut);
        assert!(path.exists(), "a cota gravada depois da pergunta é de um login novo");
        crate::quota::record(&quota, &path, NOW - 100.0).unwrap();
        assert_eq!(refresh(&program, &account, home.path(), &env, true, || NOW), Outcome::SignedOut);
        assert!(!path.exists(), "a cota de antes da pergunta é do login que saiu");
    }
}
