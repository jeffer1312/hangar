//! Contas Claude com o login perto de vencer. Só um /login novo estende a autorização: avisada antes,
//! a pessoa refaz o login sem ver as sessões caírem.
use std::path::Path;

use serde_json::{Value, json};

use crate::accounts::claude_refresh::LoginFacts;

/// O aviso aparece um dia antes do vencimento.
pub const WARN_S: f64 = 24.0 * 3600.0;

/// `{label, expires_at}` das contas com renovação que vence em até `WARN_S` (ou já venceu), da que vence primeiro.
pub fn expiring(catalog: &Value, aliases: &serde_json::Map<String, Value>, facts: impl Fn(&Path) -> LoginFacts, now: f64) -> Vec<Value> {
    let mut out: Vec<(f64, Value)> = catalog.as_array().into_iter().flatten().filter_map(|row| {
        let path = row["path"].as_str()?;
        let login = facts(Path::new(path));
        let at = login.refresh_expires_at.filter(|at| login.has_refresh && *at - now < WARN_S)?;
        let id = format!("claude:{path}");
        let label = aliases.get(&id).and_then(Value::as_str).or_else(|| row["label"].as_str()).unwrap_or(path);
        Some((at, json!({"label": label, "expires_at": at})))
    }).collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, row)| row).collect()
}

/// Leitura do disco: catálogo, apelidos e credencial de cada conta.
pub fn read(home: &Path, claude_base: &Path, now: f64) -> Vec<Value> {
    let mut env = crate::accounts::environment::AccountEnvironment::capture();
    env.home = home.to_path_buf();
    env.claude_base = claude_base.to_path_buf();
    let catalog = match crate::accounts::AccountService::new(env.clone()).claude_catalog() {
        Ok(catalog) => catalog,
        Err(_) => {
            tracing::warn!(code = "login_expiring_catalog_unread", "catálogo de contas Claude ilegível; sem aviso de login vencendo");
            return Vec::new();
        }
    };
    let aliases = crate::accounts::quotas::other::load(&env).aliases;
    expiring(&catalog, &aliases, crate::accounts::claude_refresh::login_facts, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(refresh: bool, at: Option<f64>) -> LoginFacts {
        LoginFacts { stored: "arquivo", has_access: true, has_refresh: refresh, cleared: false, expires_at: None,
            refresh_expires_at: at, ended: None, written_at: None }
    }

    #[test]
    fn only_logins_ending_within_a_day_are_told_soonest_first() {
        let now = 1_000_000.0;
        let catalog = json!([{"path":"/a","label":"a"},{"path":"/b","label":"b"},{"path":"/c","label":"c"},{"path":"/d","label":"d"},{"path":"/e","label":"e"}]);
        let mut aliases = serde_json::Map::new();
        aliases.insert("claude:/b".into(), json!("Felizardo 2"));
        let rows = expiring(&catalog, &aliases, |path| match path.to_str().unwrap() {
            "/a" => facts(true, Some(now + 20.0 * 3600.0)),
            "/b" => facts(true, Some(now - 60.0)),
            "/c" => facts(true, Some(now + 48.0 * 3600.0)),
            "/d" => facts(false, Some(now + 3600.0)),
            _ => facts(true, None),
        }, now);
        assert_eq!(rows, vec![
            json!({"label":"Felizardo 2","expires_at":now - 60.0}),
            json!({"label":"a","expires_at":now + 20.0 * 3600.0}),
        ]);
    }
}
