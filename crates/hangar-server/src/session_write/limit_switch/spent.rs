//! As contas que já bateram o limite, como ficam no `limit-spent.json`.
use hangar_session_open_policy::{LOGIN_SPENT_S,SpentAccounts,SpentMark};

/// O alvo de antes da mudança de crate: ele vai na telemetria como o módulo do aviso.
const WARN_TARGET:&str = "hangar_server::session_write::limit_switch";

/// O caminho da conta sem link no meio, a forma em que ela é comparada e gravada.
pub fn resolved_path(path: &str) -> String {
    hangar_core::account_env::resolve_account_path(std::path::Path::new(path))
        .to_string_lossy()
        .into_owned()
}

/// Normaliza a chave da conta em `limit-spent.json` no formato canônico por credencial
/// (`claude:<real>`, `codex:<real>`, `antigravity:<real>`, `kimi:<provider>`). Chaves legadas sem prefixo
/// são tratadas como contas Claude.
pub fn spent_key(key: &str) -> String {
    if let Some(rest) = key.strip_prefix("claude:") {
        format!("claude:{}", resolved_path(rest))
    } else if let Some(rest) = key.strip_prefix("codex:") {
        format!("codex:{}", resolved_path(rest))
    } else if let Some(rest) = key.strip_prefix("antigravity:") {
        format!("antigravity:{}", resolved_path(rest))
    } else if key.starts_with("kimi:") {
        key.to_owned()
    } else {
        format!("claude:{}", resolved_path(key))
    }
}

/// A pasta da conta Claude da chave; `None` nas chaves dos outros agentes.
pub fn claude_dir_of_key(key: &str) -> Option<&str> {
    if let Some(rest) = key.strip_prefix("claude:") {
        Some(rest)
    } else if key.starts_with("codex:") || key.starts_with("antigravity:") || key.starts_with("kimi:") {
        None
    } else {
        Some(key)
    }
}

/// As marcas que ainda valem: a de login recusado sai quando o login Claude foi refeito depois dela.
/// `relogin_at` diz quando a credencial da pasta foi gravada, se ela tem com o que subir o Claude. Os outros
/// provedores (`codex:`, `antigravity:`, `kimi:`) preservam a marca sem essa consulta.
pub fn without_relogged(spent:SpentAccounts,relogin_at:impl Fn(&str) -> Option<f64>) -> SpentAccounts {
    spent
        .into_iter()
        .filter(|(key, mark)| {
            let Some(dir) = claude_dir_of_key(key) else {
                return true;
            };
            !mark.relogged(|| relogin_at(dir))
        })
        .collect()
}

/// Expõe entradas `claude:<real_path>` também sob `<real_path>` para o `hangar-session-open-policy`.
pub fn expose_claude_paths(mut spent: SpentAccounts) -> SpentAccounts {
    let aliases: Vec<(String, SpentMark)> = spent
        .iter()
        .filter_map(|(key, mark)| key.strip_prefix("claude:").map(|path| (path.to_owned(), *mark)))
        .collect();
    for (path, mark) in aliases {
        spent.entry(path).or_insert(mark);
    }
    spent
}

/// Só leitura de cota posterior ao limite mais recente libera a conta; marca sem hora não é liberada por leitura.
pub fn latest_at(old: Option<f64>, new: Option<f64>) -> Option<f64> {
    old.zip(new).map(|(old, new)| old.max(new))
}

fn merge_spent_mark(old: SpentMark, new: SpentMark) -> SpentMark {
    match (old, new) {
        (
            SpentMark::Recorded { until: old_u, at: old_at, login: old_login },
            SpentMark::Recorded { until: new_u, at: new_at, login: new_login },
        ) => SpentMark::Recorded {
            until: old_u.max(new_u),
            at: latest_at(old_at, new_at),
            login: old_login.zip(new_login).map(|(a, b)| a.max(b)),
        },
        (_, other) => other,
    }
}

/// O formato antigo não dizia quando bateu: a data do arquivo é uma referência conservadora.
pub fn read_spent(file:&std::path::Path) -> SpentAccounts {
    let file = match std::fs::File::open(file) {
        Ok(file)=>file,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound { tracing::warn!(target:WARN_TARGET,code="limit_spent_read_failed",kind=?error.kind(),"contas gastas ilegíveis; começam vazias"); }
            return Default::default();
        },
    };
    let at = file.metadata().ok().and_then(|m|m.modified().ok())
        .and_then(|at|at.duration_since(std::time::UNIX_EPOCH).ok()).map(|at|at.as_secs_f64());
    let raw:SpentAccounts = serde_json::from_reader(file).unwrap_or_else(|error| {
        tracing::warn!(target:WARN_TARGET,code="limit_spent_read_failed",error = &error as &dyn std::error::Error,"contas gastas ilegíveis; começam vazias");
        Default::default()
    });
    let mut normalized = SpentAccounts::new();
    for (raw_key, mut mark) in raw {
        if let SpentMark::Legacy(until) = mark {
            // A marca curta antiga também pode ser de login recusado; sem a causa, conserva a proteção.
            mark = SpentMark::Recorded {until,at:at.filter(|at|until > *at + LOGIN_SPENT_S),login:None};
        }
        let key = spent_key(&raw_key);
        normalized
            .entry(key)
            .and_modify(|existing| *existing = merge_spent_mark(*existing, mark))
            .or_insert(mark);
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_without_an_hour_stays_unreleased_by_readings_when_merged() {
        let merged = merge_spent_mark(SpentMark::Recorded {until:5000.0,at:Some(1500.0),login:None},SpentMark::Recorded {until:4000.0,at:None,login:None});
        assert!(matches!(merged,SpentMark::Recorded {until,at:None,..} if until == 5000.0),"marca sem hora segue sem liberação por leitura");
    }
}
