//! As credenciais que esta máquina conhece, numa lista só: contas Claude, chaves do `engines.json`, contas Codex,
//! contas do Antigravity e as fontes do Kimi. A lista de Contas e as etiquetas partem dela.
use super::{AccountService, Provider, catalog::Account, quotas::other};
use serde_json::{Map, Value, json};
use std::time::Duration;

pub(super) const CODEX_AUTH_DEADLINE: Duration = Duration::from_secs(3);

/// Nome natural do motor: o `label` texto, senão o nome; `label` de outro tipo tira o motor da lista.
fn engine_natural(name: &str, data: &Map<String, Value>) -> Option<Value> {
    match data.get("label") {
        Some(label @ Value::String(_)) if !other::falsy(label) => Some(label.clone()),
        Some(label) if !other::falsy(label) => None,
        _ => Some(json!(name)),
    }
}

/// O que a linha de `/api/credenciais` lê além do id e do nome.
pub enum Origin { Claude(Value, Account), Engine(Map<String, Value>), Codex(Account), Kimi, Antigravity(hangar_antigravity::Account) }

pub struct Listed { pub id: String, pub natural: Value, pub origin: Origin }

/// As contas de `/api/credenciais`, na ordem dela, sem login nem cota. As etiquetas usam esta mesma
/// lista: o id é o elo entre as duas. Catálogo ilegível tira só a parte dele e volta com o código.
pub fn listed_ids(service: &AccountService, config: &other::Config) -> (Vec<Listed>, Vec<(Provider, &'static str)>) {
    let mut out = vec![];
    let mut problems = vec![];
    match service.claude_listed() {
        Ok(claude) => out.extend(claude.into_iter().map(|(row, account)| Listed {
            id: format!("claude:{}", row["path"].as_str().unwrap_or_default()),
            natural: row["label"].clone(),
            origin: Origin::Claude(row, account),
        })),
        Err(err) => problems.push((Provider::Claude, err.code)),
    }
    // Motor torto sai da lista; o código dele já foi ao diário pela cota (`config.problems`).
    for (name, data) in config.engines.iter().filter(|(name, _)| other::engine_name_ok(name)) {
        let Some(data) = data.as_object() else { continue };
        let Some(natural) = engine_natural(name, data) else { continue };
        if data.get("base_url").is_some_and(|base| !base.is_null() && !base.is_string()) {
            continue;
        }
        out.push(Listed { id: format!("chave:{name}"), natural, origin: Origin::Engine(data.clone()) });
    }
    match service.visible_codex_accounts() {
        Ok(codex) => out.extend(codex.into_iter().map(|account| Listed {
            id: format!("codex:{}", super::catalog::resolved(&account.home).to_string_lossy()),
            natural: json!(account.id),
            origin: Origin::Codex(account),
        })),
        Err(err) => problems.push((Provider::Codex, err.code)),
    }
    // Contas Google do Antigravity: do login o Hangar só lê o log do agy (o e-mail), nunca o token; a cota vem do arquivo dela.
    // A padrão só aparece onde o agy já foi usado; máquina sem ele não ganha linha.
    for account in hangar_antigravity::paths::known_accounts(&service.env.home).into_iter()
        .filter(|a| !a.is_default() || a.data_dir(&service.env.home).is_dir()) {
        let dir = account.gemini_dir(&service.env.home);
        let natural = json!(super::antigravity::label(&account));
        out.push(Listed { id: format!("antigravity:{}", super::catalog::resolved(&dir).to_string_lossy()), natural, origin: Origin::Antigravity(account) });
    }
    // Mesma fonte e mesmo nome das linhas Kimi da cota.
    for source in config.sources.iter().filter(|s| s.id.starts_with("kimi:")) {
        let suffix = source.id.split_once(':').map_or("", |(_, tail)| tail);
        let natural = if other::falsy(&source.label) { json!(suffix) } else { source.label.clone() };
        out.push(Listed { id: source.id.clone(), natural, origin: Origin::Kimi });
    }
    (out, problems)
}
