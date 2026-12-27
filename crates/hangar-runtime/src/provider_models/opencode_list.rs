//! Os modelos que o serviço do OpenCode oferece numa pasta, lidos só pelo cliente dele.
use hangar_api::agent_models::ModelOffer;
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

/// Famílias na ordem do seletor, com o que as identifica no nome do modelo. As outras saem da primeira palavra do nome.
const FAMILIES: [(&str, &[&str]); 14] = [("Claude", &["claude"]), ("GPT", &["gpt", "codex"]), ("Gemini", &["gemini"]), ("DeepSeek", &["deepseek"]),
    ("Kimi", &["kimi"]), ("GLM", &["glm"]), ("Qwen", &["qwen"]), ("Grok", &["grok"]), ("MiniMax", &["minimax"]), ("MiMo", &["mimo"]), ("Muse", &["muse"]),
    ("Mistral", &["mistral", "devstral", "codestral", "magistral"]), ("Nemotron", &["nemotron"]), ("Llama", &["llama"])];

pub const LIST_WAIT: Duration = Duration::from_secs(10);

pub const LIST_POLL: Duration = Duration::from_millis(300);

/// O que o app mostra de cada modelo. O item do OpenCode traz a chave da API em `settings`: só estes campos saem.
pub fn public(answer: &Value, providers: &Value) -> Vec<Value> {
    let names: HashMap<&str, &str> = providers["data"].as_array().into_iter().flatten()
        .filter_map(|one| Some((one["id"].as_str()?, one["name"].as_str()?))).collect();
    answer["data"].as_array().into_iter().flatten()
        .filter(|model| model["enabled"] != false)
        .filter_map(|model| {
            let (id, provider) = (full_id(model)?, model["providerID"].as_str()?);
            let efforts: Vec<&str> = model["variants"].as_array().into_iter().flatten().filter_map(|one| one["id"].as_str()).collect();
            Some(json!({"id": id, "name": model["name"].as_str().unwrap_or(&id), "efforts": efforts,
                "provider_name": names.get(provider).unwrap_or(&provider), "free": free(model),
                "offer": offer(model, provider, names.get(provider).unwrap_or(&provider), &id)}))
        })
        .collect()
}

fn offer(model: &Value, provider: &str, provider_name: &str, id: &str) -> ModelOffer {
    let name = model["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(id);
    let (family, family_order) = family(name);
    ModelOffer { provider: provider.into(), provider_name: provider_name.into(), free: free(model), same: same(name, free(model)), family, family_order,
        released: model["time"]["released"].as_i64().unwrap_or(0), price: price(model) }
}

/// O preço de partida: as faixas com `tier` só valem para contexto maior.
fn price(model: &Value) -> Option<(f64, f64)> {
    let tiers = model["cost"].as_array()?;
    let base = tiers.iter().find(|tier| tier["tier"].is_null()).or(tiers.first())?;
    Some((base["input"].as_f64()?, base["output"].as_f64()?))
}

/// Cada provedor pontua o nome do seu jeito ("GLM 5.4", "GLM-5.4"), e o grátis leva "Free" no fim. Só o grátis de verdade
/// o perde: um provedor que vende "X" e "X (free)" tem dois modelos.
fn same(name: &str, free: bool) -> String {
    let lower = name.to_lowercase();
    let mut words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '.' && c != '+').filter(|word| !word.is_empty()).collect();
    if free && words.len() > 1 && words.last() == Some(&"free") { words.pop(); }
    if words.is_empty() { return lower; }
    let mut key = String::new();
    for word in words {
        // Colados, "3 5B" e "35B" seriam o mesmo.
        if key.ends_with(|c: char| c.is_numeric()) && word.starts_with(|c: char| c.is_numeric()) { key.push('-'); }
        key.push_str(word);
    }
    key
}

fn family(name: &str) -> (Option<String>, u32) {
    let lower = name.to_lowercase();
    if let Some(at) = FAMILIES.iter().position(|(_, marks)| marks.iter().any(|mark| lower.contains(mark))) {
        return (Some(FAMILIES[at].0.into()), at as u32);
    }
    let first: String = name.trim_start().chars().take_while(|c| c.is_alphabetic()).collect();
    ((first.chars().count() > 1).then_some(first), FAMILIES.len() as u32)
}

/// Só no provedor do próprio OpenCode: num login por assinatura o custo também vem zerado, e o modelo não é de graça.
pub fn free(model: &Value) -> bool {
    model["providerID"] == "opencode" && model["cost"].as_array().is_some_and(|tiers| !tiers.is_empty()
        && tiers.iter().all(|tier| tier["input"].as_f64() == Some(0.0) && tier["output"].as_f64() == Some(0.0)))
}

pub fn full_id(model: &Value) -> Option<String> {
    Some(format!("{}/{}", model["providerID"].as_str()?, model["id"].as_str()?))
}

/// O serviço recém-aberto, ou numa pasta que ele ainda não leu, responde vazio por um instante.
pub async fn settled(client: &hangar_opencode::client::Client, path: &str, ready: impl Fn(&Value) -> bool) -> Result<Value, hangar_opencode::client::CallError> {
    let end = tokio::time::Instant::now() + LIST_WAIT;
    loop {
        let answer = client.call("GET", path, None).await?;
        if ready(&answer) || tokio::time::Instant::now() >= end { return Ok(answer); }
        tokio::time::sleep(LIST_POLL).await;
    }
}

pub fn offered(models: &[Value], model: Option<&str>, effort: Option<&str>) -> Result<(), &'static str> {
    let chosen = models.iter().find(|one| one["id"].as_str() == model).ok_or("o OpenCode não oferece esse modelo nesta pasta")?;
    match effort {
        Some(effort) if !chosen["efforts"].as_array().is_some_and(|list| list.iter().any(|one| one == effort)) => Err("esse modelo não tem esse esforço"),
        _ => Ok(()),
    }
}

/// O modelo e o esforço existem na pasta: a conversa nova com outro só falharia na primeira mensagem.
pub async fn offers(client: &hangar_opencode::client::Client, directory: &str, model: &str, effort: Option<&str>) -> Result<bool, hangar_opencode::client::CallError> {
    let path = format!("/api/model?{}", hangar_opencode::client::directory_query(directory));
    let has = |answer: &Value, effort: Option<&str>| offered(&public(answer, &Value::Null), Some(model), effort).is_ok();
    // Numa pasta ainda não lida os provedores chegam aos poucos: faltar na primeira resposta não é recusa.
    let answer = settled(client, &path, |answer| has(answer, None)).await?;
    Ok(has(&answer, effort))
}
