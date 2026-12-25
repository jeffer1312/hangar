//! O catálogo de modelos de uma conta: leitura do formato de cada CLI e conferência da escolha contra ele.
use serde_json::{Value, json};

pub fn parse(
    provider: &str,
    catalog: &Value,
    current: Option<&str>,
) -> Result<Vec<Value>, &'static str> {
    let rows = catalog
        .get(if provider == "claude" {
            "models"
        } else {
            "data"
        })
        .and_then(Value::as_array)
        .ok_or("Catálogo de modelos inválido.")?;
    // Nenhuma linha com níveis é CLI ou motor que não os informa; havendo alguma, a linha sem eles é modelo sem esforço.
    let has_levels = provider == "claude" && rows.iter().any(|row| row["supportedEffortLevels"].is_array());
    let mut out = Vec::new();
    for model in rows {
        let Some(id) = model
            .get(if provider == "claude" {
                "value"
            } else {
                "model"
            })
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if model["hidden"].as_bool() == Some(true) {
            continue;
        }
        let name = model["displayName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let description = model["description"].as_str().unwrap_or("");
        if provider == "claude" {
            let active = current
                .map(|current| current == id || model["resolvedModel"].as_str() == Some(current))
                .unwrap_or(id == "default");
            let mut row = json!({"id":id,"name":name,"desc":description,"active":active});
            if has_levels {
                row["efforts"] = model["supportedEffortLevels"].as_array().into_iter().flatten()
                    .filter(|level| level.as_str().is_some_and(|level| crate::resolve::EFFORT_CLAUDE.contains(&level)))
                    .cloned().collect();
            }
            out.push(row);
        } else {
            let list = |key: &str| -> Result<Vec<Value>, &'static str> {
                match model.get(key) {
                    None | Some(Value::Null) => Ok(Vec::new()),
                    Some(Value::Array(rows)) => Ok(rows.clone()),
                    _ => Err("Capacidades de modelo inválidas."),
                }
            };
            let efforts: Vec<_> = list("supportedReasoningEfforts")?
                .iter()
                .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                .collect();
            let services: Vec<_> = list("serviceTiers")?
                .into_iter()
                .filter(|s| {
                    s["id"].as_str().is_some_and(|id| !id.is_empty())
                        && s["hidden"].as_bool() != Some(true)
                })
                .collect();
            out.push(json!({"id":id,"name":name,"desc":description,"efforts":efforts,
                "default_effort":model["defaultReasoningEffort"],"service_tiers":services,
                "default_service_tier":model["defaultServiceTier"],"additional_speed_tiers":list("additionalSpeedTiers")?}));
        }
    }
    if out.is_empty() {
        Err("O catálogo não devolveu nenhum modelo disponível.")
    } else {
        Ok(out)
    }
}

pub fn validate(
    models: &[Value],
    model: Option<&str>,
    effort: Option<&str>,
    tier: Option<&str>,
) -> Result<(), String> {
    if tier.is_some_and(|t| !crate::ServiceTier::NAMES.contains(&t)) {
        return Err("service_tier: use default, priority ou ultrafast".into());
    }
    let fast = tier.filter(|t| *t != "default");
    let Some(model) = model else {
        return match fast {
            Some(tier) => Err(format!("service_tier {tier} exige modelo explícito do catálogo do Codex")),
            None => Ok(()),
        };
    };
    let row = models
        .iter()
        .find(|row| row["id"].as_str() == Some(model))
        .ok_or_else(|| format!("Modelo fora do catálogo: {model}"))?;
    if let Some(effort) = effort
        && !row["efforts"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|e| e.as_str() == Some(effort)))
    {
        return Err(format!("Nível fora do suporte de {model}: {effort}"));
    }
    // O Ultra Fast só aparece no catálogo das contas que o têm (Pro e Pro Max).
    if let Some(tier) = fast
        && !row["service_tiers"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|s| s["id"] == tier))
    {
        return Err(format!("service_tier {tier} indisponível para {model}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_model_identity_and_capabilities_and_hides_unavailable_models() {
        let models = parse("codex", &json!({"data":[
            {"model":"modelo-real","displayName":"Nome visível","description":"Descrição",
             "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],
             "defaultReasoningEffort":"low","serviceTiers":[{"id":"priority"},{"id":"oculto","hidden":true}],
             "additionalSpeedTiers":[]},
            {"model":"não-oferecer","hidden":true}]}), None).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["id"], "modelo-real");
        assert_eq!(models[0]["name"], "Nome visível");
        assert_eq!(models[0]["efforts"], json!(["low", "high"]));
        assert_eq!(models[0]["service_tiers"], json!([{"id":"priority"}]));
    }

    #[test]
    fn parse_claude_keeps_the_levels_of_each_model_only_when_the_cli_reports_them() {
        let models = parse("claude", &json!({"models":[
            {"value":"opus","supportedEffortLevels":["low","max","level-the-server-refuses"]},{"value":"old"}]}), None).unwrap();
        assert_eq!(models[0]["efforts"], json!(["low", "max"]));
        assert_eq!(models[1]["efforts"], json!([]));
        let silent = parse("claude", &json!({"models":[{"value":"opus"}]}), None).unwrap();
        assert!(silent[0].get("efforts").is_none());
    }

    #[test]
    fn empty_catalog_is_refused_without_inventing_model_aliases() {
        assert!(parse("codex", &json!({"data":[]}), None).is_err());
        assert!(parse("claude", &json!({"models":[]}), Some("default")).is_err());
        assert!(parse("codex", &json!({"data":[{"model":"só-oculto","hidden":true}]}), None).is_err());
        assert!(parse("codex", &json!({}), None).is_err(), "sem a lista não há catálogo");
    }

    #[test]
    fn effort_and_service_tier_are_validated_against_the_chosen_model() {
        let models = [json!({"id":"modelo-real","efforts":["low"],"service_tiers":[]})];
        assert!(validate(&models, Some("modelo-real"), Some("high"), None).is_err());
        assert!(validate(&models, Some("modelo-real"), None, Some("priority")).is_err());
        assert!(validate(&models, Some("fora"), Some("low"), None).is_err());
        assert!(validate(&models, Some("modelo-real"), Some("low"), None).is_ok());
        assert!(validate(&models, None, None, Some("priority")).is_err(), "priority exige modelo explícito");
        let pro = [json!({"id":"m","efforts":[],"service_tiers":[{"id":"priority"},{"id":"ultrafast"}]})];
        let plus = [json!({"id":"m","efforts":[],"service_tiers":[{"id":"priority"}]})];
        assert!(validate(&pro, Some("m"), None, Some("ultrafast")).is_ok());
        assert!(validate(&plus, Some("m"), None, Some("ultrafast")).is_err(), "Ultra Fast só onde o catálogo da conta o lista");
        assert!(validate(&plus, Some("m"), None, Some("flex")).is_err());
    }
}
