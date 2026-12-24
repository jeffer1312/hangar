//! Quando o Claude compacta sozinho, lido do `settings.json` como ele o lê.
use crate::pycompat::truthy;
use hangar_api::session::{AUTO_COMPACT_FLOOR, compact_point};
use serde_json::{Map, Value};

/// Inteiro que pode vir como texto, como os campos numéricos dos apps e as variáveis do `env` mandam.
pub fn whole(value:&Value)->Option<u64> { value.as_u64().or_else(||value.as_str().and_then(|s|s.trim().parse().ok())) }

pub const AUTO_COMPACT_ENV:&str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
pub const IDLE_COMPACT_MIN_ENV:&str = "CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS";
/// Mínimo e piso do próprio Claude Code para a compactação da sessão parada.
pub const IDLE_COMPACT_DEFAULT:u64 = 200_000;
pub const IDLE_COMPACT_FLOOR:u64 = 100_000;

pub fn idle_compact_min_tokens(settings:&Map<String,Value>) -> u64 {
    settings.get("env").and_then(|env|env.get(IDLE_COMPACT_MIN_ENV))
        .and_then(whole)
        .unwrap_or(IDLE_COMPACT_DEFAULT).max(IDLE_COMPACT_FLOOR)
}

/// Mínimo de tokens para compactar a sessão parada; `None` = o Claude não compactaria (desligado ou sem autocompact).
pub fn idle_compaction(settings:&Map<String,Value>) -> Option<u64> {
    if setting_off(settings,"idleCompaction") || auto_compact_off(settings) { return None; }
    Some(idle_compact_min_tokens(settings))
}

fn setting_off(settings:&Map<String,Value>,key:&str) -> bool { settings.get(key).is_some_and(|v|!truthy(v)) }

fn auto_compact_off(settings:&Map<String,Value>) -> bool {
    setting_off(settings,"autoCompactEnabled") || setting_off(settings,"autoCompact")
        || env_on(settings,"DISABLE_AUTO_COMPACT") || env_on(settings,"DISABLE_COMPACT")
}

/// Tokens em que o Claude compacta sozinho, só com o limite configurado: sem ele o ponto depende do modelo e da conta.
pub fn auto_compact_at(settings:&Map<String,Value>,model:Option<&str>,window:u64) -> Option<u64> {
    if auto_compact_off(settings) { return None; }
    Some(compact_point(auto_compact_window(settings,base_model(model))?,Some(window)))
}

/// Autocompact ligado e sem limite escolhido: quem decide o ponto é o Claude.
pub fn claude_picks_compaction(settings:&Map<String,Value>,model:Option<&str>) -> bool {
    !auto_compact_off(settings) && !compact_pct_set(settings) && auto_compact_window(settings,base_model(model)).is_none()
}

fn base_model(model:Option<&str>) -> Option<&str> { model.map(|m|m.strip_suffix("[1m]").unwrap_or(m)) }

fn compact_pct_set(settings:&Map<String,Value>) -> bool {
    settings.get("env").and_then(|env|env.get("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE")).is_some_and(|v|v.as_str().is_none_or(|s|!s.trim().is_empty()))
}

/// Limite do autocompact configurado, em tokens, na precedência do Claude: a variável, o do modelo e o geral. `None`
/// também com `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`, que desloca o ponto dentro do limite.
fn auto_compact_window(settings:&Map<String,Value>,model:Option<&str>) -> Option<u64> {
    if compact_pct_set(settings) { return None; }
    if let Some(limit)=settings.get("env").and_then(|env|env.get(AUTO_COMPACT_ENV)).and_then(compact_window_tokens) { return Some(limit); }
    // "auto" no modelo é a janela ajustada pelo Claude, que ele não publica: não cai no geral.
    let of_model=model.and_then(|m|settings.get("modelSettings")?.get(m)?.get("autoCompactWindow"));
    of_model.or_else(||settings.get("autoCompactWindow")).and_then(compact_window_tokens)
}

/// Número, texto numérico ou com sufixo `k`/`M`; abaixo do mínimo dele o Claude ignora.
pub fn compact_window_tokens(value:&Value) -> Option<u64> {
    let tokens=match value {
        Value::String(text)=>{
            let text=text.trim().to_ascii_lowercase();
            let (digits,unit)=match text.as_bytes().last()? { b'k'=>(&text[..text.len()-1],1_000), b'm'=>(&text[..text.len()-1],1_000_000), _=>(text.as_str(),1) };
            digits.parse::<u64>().ok()?.checked_mul(unit)?
        }
        other=>other.as_u64()?,
    };
    (tokens>=AUTO_COMPACT_FLOOR).then_some(tokens)
}

/// Como o Claude lê uma variável booleana: só 1/true/yes/on liga; "0" e "false" não ligam.
pub fn env_value_on(value:&Value) -> bool {
    match value {
        Value::String(s)=>["1","true","yes","on"].contains(&s.trim().to_ascii_lowercase().as_str()),
        other=>other.as_u64()==Some(1) || other.as_bool()==Some(true),
    }
}

/// A variável ligada no `env` do settings.json, lida como o Claude a lê.
pub fn env_on(settings:&Map<String,Value>, key:&str) -> bool {
    settings.get("env").and_then(|env|env.get(key)).is_some_and(env_value_on)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings(value:Value) -> Map<String,Value> { value.as_object().unwrap().clone() }

    #[test]
    fn follows_the_claude_setting_and_floor() {
        assert_eq!(idle_compaction(&settings(json!({}))),Some(IDLE_COMPACT_DEFAULT));
        assert_eq!(idle_compaction(&settings(json!({"idleCompaction":false}))),None);
        assert_eq!(idle_compaction(&settings(json!({"autoCompact":false}))),None);
        assert_eq!(idle_compaction(&settings(json!({"autoCompactEnabled":false}))),None);
        assert_eq!(idle_compaction(&settings(json!({"env":{"DISABLE_AUTO_COMPACT":"1"}}))),None);
        assert_eq!(idle_compaction(&settings(json!({"env":{"DISABLE_AUTO_COMPACT":"0","DISABLE_COMPACT":"false"}}))),Some(IDLE_COMPACT_DEFAULT));
        assert_eq!(idle_compaction(&settings(json!({"env":{"CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS":"150000"}}))),Some(150_000));
        assert_eq!(idle_compaction(&settings(json!({"env":{"CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS":"5000"}}))),Some(IDLE_COMPACT_FLOOR));
    }

    #[test]
    fn auto_compact_window_follows_the_claude_precedence() {
        let window=|value:Value|auto_compact_window(&settings(value),Some("claude-opus-5-5"));
        assert_eq!(window(json!({})),None);
        assert_eq!(window(json!({"autoCompactWindow":500000})),Some(500_000));
        assert_eq!(window(json!({"autoCompactWindow":500000,"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":700000}}})),Some(700_000));
        assert_eq!(window(json!({"autoCompactWindow":500000,"modelSettings":{"claude-sonnet-5-5":{"autoCompactWindow":700000}}})),Some(500_000));
        assert_eq!(window(json!({"autoCompactWindow":500000,"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":"auto"}}})),None);
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"550000"},"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":1000000}}})),Some(550_000));
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"550k"}})),Some(550_000));
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"5000"},"autoCompactWindow":500000})),Some(500_000));
        assert_eq!(window(json!({"env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"550000","CLAUDE_AUTOCOMPACT_PCT_OVERRIDE":"80"}})),None);
    }
}
