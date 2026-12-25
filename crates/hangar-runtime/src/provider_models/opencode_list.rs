//! Os modelos que o serviço do OpenCode oferece numa pasta, lidos só pelo cliente dele.
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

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
                "provider_name": names.get(provider).unwrap_or(&provider), "free": free(model)}))
        })
        .collect()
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
