//! Modos de permissão do Hangar como regras da sessão do OpenCode. As regras da sessão entram depois das do
//! agente e valem também para os subagentes dela.

use serde_json::{Value, json};

/// O que sai da máquina ou a altera, mais as ferramentas de servidor MCP (`servidor_ferramenta`), que o OpenCode libera
/// por padrão. Leitura dentro da pasta segue a regra do próprio OpenCode.
const GUARDED: [&str; 6] = ["*_*", "shell", "edit", "webfetch", "websearch", "external_directory"];

pub struct Rules { pub agent: &'static str, pub permissions: Value }

/// `None` no modo vazio devolve a sessão às regras do OpenCode; nome desconhecido não vira regra nenhuma.
pub fn rules(mode: Option<&str>) -> Option<Rules> {
    let Some(mode) = mode else { return Some(Rules { agent: "build", permissions: json!([]) }) };
    let guarded = |edit: &str| GUARDED.iter().map(|action| rule(action, if *action == "edit" { edit } else { "ask" })).collect::<Vec<_>>();
    let (agent, permissions) = match mode {
        "manual" => ("build", guarded("ask")),
        "acceptEdits" => ("build", guarded("allow")),
        "plan" => ("plan", guarded("deny")),
        "bypassPermissions" => ("build", vec![rule("*", "allow")]),
        _ => return None,
    };
    Some(Rules { agent, permissions: Value::Array(permissions) })
}

fn rule(action: &str, effect: &str) -> Value { json!({"action": action, "resource": "*", "effect": effect}) }

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(rules: &Value, action: &str) -> Option<String> {
        rules.as_array().unwrap().iter().rfind(|rule| rule["action"] == action || rule["action"] == "*")
            .and_then(|rule| rule["effect"].as_str()).map(str::to_owned)
    }

    #[test]
    fn every_mode_but_bypass_asks_before_running_a_command() {
        for mode in ["manual", "acceptEdits", "plan", "bypassPermissions"] {
            let found = rules(Some(mode)).unwrap().permissions;
            let expected = if mode == "bypassPermissions" { "allow" } else { "ask" };
            for action in ["shell", "*_*"] { assert_eq!(effect(&found, action).as_deref(), Some(expected), "{mode} {action}"); }
        }
        assert_eq!(effect(&rules(Some("plan")).unwrap().permissions, "edit").as_deref(), Some("deny"));
        assert_eq!(effect(&rules(Some("acceptEdits")).unwrap().permissions, "edit").as_deref(), Some("allow"));
    }

    #[test]
    fn an_unknown_mode_never_becomes_a_rule() {
        assert!(rules(Some("auto")).is_none());
        assert_eq!(rules(None).unwrap().permissions, json!([]));
    }
}
