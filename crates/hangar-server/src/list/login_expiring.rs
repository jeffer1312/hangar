//! Contas Claude com o login perto de vencer. Só um /login novo estende a autorização: avisada antes,
//! a pessoa refaz o login sem ver as sessões caírem.
use std::path::Path;

use serde_json::{Value, json};

use crate::accounts::claude_refresh::LoginFacts;

/// O aviso aparece doze horas antes do vencimento.
pub const WARN_S: f64 = 12.0 * 3600.0;
/// Conta largada com o login vencido não fica com a faixa para sempre.
const STALE_S: f64 = 24.0 * 3600.0;

/// `{label, expires_at}` das contas com renovação que vence em até `WARN_S` (ou já venceu), da que vence primeiro.
/// O rótulo do catálogo já traz o apelido da conta. `None`: alguma credencial não se leu, e o último aviso fica.
pub fn expiring(catalog: &Value, facts: impl Fn(&Path) -> LoginFacts, now: f64) -> Option<Vec<Value>> {
    let mut unreadable = false;
    let mut out: Vec<(f64, Value)> = catalog.as_array().into_iter().flatten().filter_map(|row| {
        let path = row["path"].as_str()?;
        let login = facts(Path::new(path));
        if login.stored == "ilegivel" {
            unreadable = true;
            return None;
        }
        // Na recusa o CLI esvazia os tokens e pode manter o prazo da renovação: o login acabou na regravação.
        let at = if login.cleared { login.written_at } else { login.refresh_expires_at.filter(|_| login.has_refresh) }
            .filter(|at| *at - now < WARN_S && now - *at < STALE_S)?;
        let label = row["label"].as_str().unwrap_or(path);
        Some((at, json!({"label": label, "expires_at": at})))
    }).collect();
    if unreadable {
        tracing::warn!(code = "login_expiring_credentials_unread", "credencial de conta Claude ilegível; o aviso de login vencendo fica como estava");
        return None;
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(out.into_iter().map(|(_, row)| row).collect())
}

/// Leitura do disco: catálogo e credencial de cada conta. `None`: o catálogo não se leu, e o último aviso fica.
pub fn read(home: &Path, claude_base: &Path, now: f64) -> Option<Vec<Value>> {
    // No macOS a credencial mora no chaveiro: um arquivo que sobrou não diz o prazo do login em uso.
    if cfg!(target_os = "macos") {
        return Some(Vec::new());
    }
    let mut env = crate::accounts::environment::AccountEnvironment::capture();
    env.home = home.to_path_buf();
    env.claude_base = claude_base.to_path_buf();
    let catalog = match crate::accounts::AccountService::new(env).claude_catalog() {
        Ok(catalog) => catalog,
        Err(_) => {
            tracing::warn!(code = "login_expiring_catalog_unread", "catálogo de contas Claude ilegível; o aviso de login vencendo fica como estava");
            return None;
        }
    };
    expiring(&catalog, crate::accounts::claude_refresh::login_facts, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(refresh: bool, at: Option<f64>) -> LoginFacts {
        LoginFacts { stored: "arquivo", has_access: true, has_refresh: refresh, cleared: false, expires_at: None,
            refresh_expires_at: at, ended: None, written_at: None }
    }

    #[test]
    fn a_login_erased_by_the_cli_stays_until_it_is_redone_and_an_old_one_goes() {
        let now = 1_000_000.0;
        let catalog = json!([{"path":"/apagada","label":"apagada"},{"path":"/largada","label":"largada"},{"path":"/sem-oauth","label":"sem-oauth"}]);
        let rows = expiring(&catalog, |path| match path.to_str().unwrap() {
            "/apagada" => LoginFacts { has_access: false, has_refresh: false, cleared: true, refresh_expires_at: Some(now + 86400.0), written_at: Some(now - 600.0), ..facts(false, None) },
            "/sem-oauth" => LoginFacts { has_access: false, has_refresh: false, written_at: Some(now - 60.0), ..facts(false, None) },
            _ => facts(true, Some(now - 3.0 * 86400.0)),
        }, now);
        assert_eq!(rows, Some(vec![json!({"label":"apagada","expires_at":now - 600.0})]));
    }

    #[test]
    fn an_unreadable_credential_keeps_the_last_banner() {
        let catalog = json!([{"path":"/a","label":"a"},{"path":"/b","label":"b"}]);
        let rows = expiring(&catalog, |path| match path.to_str().unwrap() {
            "/a" => facts(true, Some(1000.0 + 3600.0)),
            _ => LoginFacts { stored: "ilegivel", ..facts(false, None) },
        }, 1000.0);
        assert_eq!(rows, None);
    }

    #[test]
    fn only_logins_ending_within_twelve_hours_are_told_soonest_first() {
        let now = 1_000_000.0;
        let catalog = json!([{"path":"/a","label":"a"},{"path":"/b","label":"Felizardo 2"},{"path":"/c","label":"c"},{"path":"/d","label":"d"},{"path":"/e","label":"e"}]);
        let rows = expiring(&catalog, |path| match path.to_str().unwrap() {
            "/a" => facts(true, Some(now + 11.0 * 3600.0)),
            "/b" => facts(true, Some(now - 60.0)),
            "/c" => facts(true, Some(now + 13.0 * 3600.0)),
            "/d" => facts(false, Some(now + 3600.0)),
            _ => facts(true, None),
        }, now);
        assert_eq!(rows, Some(vec![
            json!({"label":"Felizardo 2","expires_at":now - 60.0}),
            json!({"label":"a","expires_at":now + 11.0 * 3600.0}),
        ]));
    }
}
