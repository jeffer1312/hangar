//! Os modelos do Claude que as telas da memória oferecem, com a versão de cada um, tirados do último
//! catálogo que o CLI devolveu.
use hangar_dream::config::EFFORTS;
use serde_json::{Value, json};

use crate::host::MemoryState;

const FAMILIES: [(&str, &str); 3] = [("sonnet", "Sonnet"), ("opus", "Opus"), ("haiku", "Haiku")];
/// Versões fixas oferecidas por família, das mais novas.
const PINNED: usize = 2;

pub(crate) fn options(st: &MemoryState) -> Vec<Value> {
    from_catalog(&st.host.claude_models())
}

/// O esforço só vai ao CLI se o modelo o aceita: um app antigo troca o modelo sem limpar o nível gravado.
/// Modelo fora do catálogo passa como veio. `catalog` só é lido quando há esforço a conferir.
pub fn accepted_effort<'a>(catalog: impl FnOnce() -> Vec<Value>, model: &str, effort: Option<&'a str>) -> Option<&'a str> {
    effort.filter(|level| accepts(&catalog(), model, level))
}

fn accepts(rows: &[Value], model: &str, level: &str) -> bool {
    rows.iter()
        .find(|row| row["value"] == model || row["resolvedModel"] == model)
        .is_none_or(|row| efforts(row).contains(&level))
}

/// Primeiro os apelidos, que seguem a versão mais nova, depois as versões fixas. Sem catálogo ainda,
/// só os apelidos, sem versão.
fn from_catalog(rows: &[Value]) -> Vec<Value> {
    let newest = FAMILIES.iter().map(|(id, family)| {
        let row = rows.iter().find(|row| row["value"] == *id);
        let name = row.and_then(|row| row["displayName"].as_str()).unwrap_or(family);
        let efforts = row.map_or_else(|| EFFORTS.to_vec(), efforts);
        json!({"id": id, "name": name, "label": format!("{name} (sempre a mais nova)"), "latest": true, "efforts": efforts})
    });
    let pinned = FAMILIES.iter().flat_map(|(id, _)| {
        let prefix = format!("claude-{id}-");
        let mut seen: Vec<&str> = Vec::new();
        rows.iter()
            // O nome desta linha é "Default", não o do modelo.
            .filter(|row| row["value"] != "default")
            .filter_map(|row| {
                let model = row["resolvedModel"].as_str().or_else(|| row["value"].as_str())?;
                if !model.starts_with(&prefix) || model.contains('[') || seen.contains(&model) {
                    return None;
                }
                seen.push(model);
                let name = row["displayName"].as_str().unwrap_or(model);
                Some(json!({"id": model, "name": name, "label": name, "latest": false, "efforts": efforts(row)}))
            })
            .take(PINNED)
            .collect::<Vec<_>>()
    });
    newest.chain(pinned).collect()
}

pub(crate) fn efforts(row: &Value) -> Vec<&str> {
    row["supportedEffortLevels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|level| EFFORTS.contains(level))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_show_the_version_they_follow_and_pinned_models_do_not_repeat() {
        let row = |value: &str, model: &str, name: &str, efforts: Value| {
            json!({"value": value, "resolvedModel": model, "displayName": name, "supportedEffortLevels": efforts})
        };
        let options = from_catalog(&[
            row("default", "claude-opus-5-5", "Default (recommended)", json!(["low"])),
            row("sonnet", "claude-sonnet-5-6", "Sonnet 5.6", json!(["low", "max", "ultracode"])),
            row("sonnet[1m]", "claude-sonnet-5-6[1m]", "Sonnet 5.6 (1M context)", json!(["low"])),
            row("claude-sonnet-5-6", "claude-sonnet-5-6", "Sonnet 5.6", json!(["low"])),
            row("claude-sonnet-5-5", "claude-sonnet-5-5", "Sonnet 5.5", json!(["low"])),
            row("claude-sonnet-5", "claude-sonnet-5", "Sonnet 5", json!(["low"])),
            row("haiku", "claude-haiku-4-5", "Haiku 4.5", Value::Null),
        ]);
        let seen: Vec<_> = options
            .iter()
            .map(|o| (o["id"].as_str().unwrap(), o["name"].as_str().unwrap(), o["latest"] == true))
            .collect();
        assert_eq!(
            seen,
            [
                ("sonnet", "Sonnet 5.6", true),
                ("opus", "Opus", true),
                ("haiku", "Haiku 4.5", true),
                ("claude-sonnet-5-6", "Sonnet 5.6", false),
                ("claude-sonnet-5-5", "Sonnet 5.5", false),
                ("claude-haiku-4-5", "Haiku 4.5", false),
            ]
        );
        assert_eq!(options[0]["efforts"], json!(["low", "max"]));
        assert_eq!(options[2]["efforts"], json!([]));
    }

    #[test]
    fn a_level_the_model_lacks_is_not_sent() {
        let rows = [
            json!({"value": "sonnet", "resolvedModel": "claude-sonnet-5-6", "supportedEffortLevels": ["low", "max"]}),
            json!({"value": "haiku", "resolvedModel": "claude-haiku-4-5"}),
        ];
        assert!(accepts(&rows, "sonnet", "max"));
        assert!(!accepts(&rows, "claude-sonnet-5-6", "high"));
        assert!(!accepts(&rows, "haiku", "low"));
        assert!(accepts(&rows, "claude-opus-5-6", "high"));
    }

    #[test]
    fn without_a_catalog_the_aliases_are_still_offered() {
        let options = from_catalog(&[]);
        assert_eq!(options.len(), 3);
        assert!(options.iter().all(|o| o["latest"] == true && o["efforts"] == json!(EFFORTS)));
    }
}
