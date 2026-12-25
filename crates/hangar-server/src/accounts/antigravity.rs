//! Contas Google do Antigravity (agy): a padrão, no ~/.gemini, e as adicionais, cada uma numa pasta
//! ~/.antigravity-<nome> usada como GEMINI_HOME. O Hangar nunca lê o token: "logado" é a resposta do agy models,
//! guardada aqui por pouco tempo.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use hangar_antigravity::{paths, probe, Account};

use super::catalog::valid_name;

pub const DEFAULT_ID: &str = "default";
pub const PROBE_LIMIT: Duration = Duration::from_secs(20);
const SIGNED_TTL: Duration = Duration::from_secs(60);
/// "Sem login" vale pouco: o login também acontece fora do Hangar (o `/login` do próprio `agy`), e a tela
/// precisa ver a conta entrar na próxima leitura.
const SIGNED_OUT_TTL: Duration = Duration::from_secs(5);

/// Quanto a leitura guardada do login vale: o "logado" um minuto, o resto poucos segundos.
fn signed_ttl(value: Option<bool>) -> Duration { if value == Some(true) { SIGNED_TTL } else { SIGNED_OUT_TTL } }

/// O agy models leva ~1 s: a lista guarda a resposta por conta.
/// Login de cada pasta com o e-mail do log, que só muda quando a conferência roda de novo.
static SIGNED: LazyLock<Mutex<HashMap<PathBuf, (Instant, Option<bool>, Option<String>)>>> = LazyLock::new(Default::default);

/// id da rota → conta. "default" é a do ~/.gemini; o resto é o <nome> de ~/.antigravity-<nome>.
pub fn account_of(home: &Path, id: &str) -> Option<(Account, Option<PathBuf>)> {
    if id == DEFAULT_ID { return Some((Account::default(), None)); }
    if !valid_name(id) { return None; }
    let dir = home.join(format!("{}{id}", paths::ACCOUNT_PREFIX));
    paths::is_account_dir(&dir).then(|| (Account::extra(dir.clone()), Some(dir)))
}

/// A conta do id, para quem está fora deste módulo (catálogo de modelos).
pub fn account(home: &Path, id: &str) -> Option<Account> { account_of(home, id).map(|(account, _)| account) }

pub fn id_of(account: &Account) -> String {
    match &account.gemini_home {
        None => DEFAULT_ID.into(),
        Some(dir) => dir.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(paths::ACCOUNT_PREFIX)).unwrap_or_default().into(),
    }
}

/// Lista os ids conhecidos do Antigravity nesta máquina (`default` + nomes das contas adicionais).
pub fn known_account_ids(home: &Path) -> Vec<String> {
    paths::known_accounts(home).iter().map(id_of).collect()
}

/// Resolve um argumento `conta` do Antigravity (nome da conta, `default`, pasta `.antigravity-<nome>` ou caminho
/// absoluto) para `Ok(None)` (conta padrão `~/.gemini`) ou `Ok(Some(dir))` (conta adicional).
/// Nome desconhecido devolve erro listando todas as opções existentes nesta máquina.
pub fn resolve_account_arg(home: &Path, raw: &str) -> Result<Option<PathBuf>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT_ID) || trimmed.eq_ignore_ascii_case("padrao") || trimmed.eq_ignore_ascii_case("padrão") {
        return Ok(None);
    }
    let as_path = Path::new(trimmed);
    if as_path == home.join(".gemini") {
        return Ok(None);
    }
    if paths::is_account_dir(as_path) {
        return Ok(Some(as_path.to_path_buf()));
    }
    let name = trimmed.strip_prefix(paths::ACCOUNT_PREFIX).unwrap_or(trimmed);
    if let Some((_, dir)) = account_of(home, name) {
        return Ok(dir);
    }
    let known = paths::known_accounts(home);
    if let Some(found) = known.iter().find(|account| id_of(account).eq_ignore_ascii_case(name)) {
        return Ok(found.gemini_home.clone());
    }
    let options: Vec<String> = known.iter().map(id_of).collect();
    Err(format!("conta '{trimmed}' não existe no Antigravity — opções disponíveis: {}", options.join(", ")))
}

/// Nome amigável da conta do Antigravity a partir de `config_dir` (`None`/vazio → `"default"`).
pub fn account_name_from_config_dir(config_dir: Option<&str>) -> String {
    let Some(dir) = config_dir.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_ID.to_owned();
    };
    let clean = dir.replace('\\', "/");
    let base = clean.rsplit('/').next().unwrap_or(dir);
    base.strip_prefix(paths::ACCOUNT_PREFIX).unwrap_or(base).to_owned()
}

/// "logado" e o e-mail com cache curto. Falha ou prazo estourado vira desconhecido (null), nunca "não logado".
pub fn signed_in(program: &Path, home: &Path, account: &Account, keys: Vec<String>) -> (Option<bool>, Option<String>) {
    let dir = account.gemini_dir(home);
    if let Some((at, value, email)) = SIGNED.lock().unwrap_or_else(|e| e.into_inner()).get(&dir).cloned() && at.elapsed() < signed_ttl(value) {
        return (value, email);
    }
    let env = match hangar_antigravity::env::cli_env(account, home, keys) {
        Ok(env) => env,
        Err(error) => {
            tracing::warn!(code = "agy_cli_home_failed", error = &error as &dyn std::error::Error, "HOME da conta adicional do Antigravity não preparado");
            return (None, None);
        }
    };
    let value = match probe::signed_in(program, home, &env, PROBE_LIMIT) {
        Ok(value) => value,
        // Erro de execução não entra no cache: a próxima leitura tenta de novo.
        Err(error) => {
            tracing::warn!(code = "agy_signed_probe_failed", error = &error as &dyn std::error::Error, "agy models não rodou para conferir o login");
            return (None, None);
        }
    };
    let email = (value == Some(true)).then(|| probe::signed_email(account, home)).flatten();
    SIGNED.lock().unwrap_or_else(|e| e.into_inner()).insert(dir, (Instant::now(), value, email.clone()));
    (value, email)
}

/// Só o que a tela de contas já guardou: a lista de credenciais não roda o agy.
pub fn cached_signed(account: &Account, home: &Path) -> Option<bool> {
    SIGNED.lock().unwrap_or_else(|e| e.into_inner()).get(&account.gemini_dir(home)).and_then(|(at, value, _)| (at.elapsed() < signed_ttl(*value)).then_some(*value)).flatten()
}

/// Consulta o login do Antigravity (reaproveitando o cache curto `SIGNED` de 60s/5s).
pub fn probe_signed(env: &crate::accounts::environment::AccountEnvironment, account: &Account) -> Option<bool> {
    let program = hangar_session_base::cli_probe::resolve_program("agy", env)?;
    let keys: Vec<String> = env.base.keys().cloned().collect();
    signed_in(&program, &env.home, account, keys).0
}

/// Nome da conta nas listas: "Google (padrão)" ou o nome da pasta adicional.
pub fn label(account: &Account) -> String {
    if account.is_default() { "Google (padrão)".into() } else { id_of(account) }
}

pub fn forget_signed(account: &Account, home: &Path) {
    SIGNED.lock().unwrap_or_else(|e| e.into_inner()).remove(&account.gemini_dir(home));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_out_reading_is_kept_only_a_few_seconds() {
        assert_eq!(signed_ttl(Some(true)), SIGNED_TTL);
        assert_eq!(signed_ttl(Some(false)), SIGNED_OUT_TTL);
        assert_eq!(signed_ttl(None), SIGNED_OUT_TTL);
        assert!(SIGNED_OUT_TTL < SIGNED_TTL);
    }
}
