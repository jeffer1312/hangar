//! Modelos do OpenCode: a lista e a troca são da API do serviço dele, com e sem terminal.
use super::{ModelError, opencode_list::{full_id, offered, public, settled}, routes::coded};
use crate::{
    routes::AppState,
    runtime::{
        gateway::RuntimeRegistry,
        protocol::{Disposition, OperationKind, RuntimeCommand},
    },
};
use hangar_api::session::SessionRow;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

const SWITCH_WAIT: Duration = Duration::from_secs(40);
const NAMES_WAIT: Duration = Duration::from_secs(5);

fn runtime(st: &Arc<AppState>) -> Result<Arc<RuntimeRegistry>, ModelError> {
    st.state.runtime.get().cloned()
        .ok_or_else(|| coded(503, "runtime_unhealthy", "o runtime do servidor ainda não subiu"))
}

async fn models(client: &hangar_opencode::client::Client, directory: &str) -> Result<Vec<Value>, ModelError> {
    let path = format!("/api/model?{}", hangar_opencode::client::directory_query(directory));
    let answer = settled(client, &path, |answer| answer["data"].as_array().is_some_and(|list| list.iter().any(|model| model["enabled"] != false))).await
        .map_err(|error| coded(502, "opencode_service_failed", &format!("o OpenCode não listou os modelos: {error}")))?;
    // Só com a pasta já lida: antes disso os nomes também podem vir vazios.
    Ok(public(&answer, &provider_names(client, directory).await))
}

/// Sem os nomes, a lista vale com o id do provedor.
async fn provider_names(client: &hangar_opencode::client::Client, directory: &str) -> Value {
    let path = format!("/api/provider?{}", hangar_opencode::client::directory_query(directory));
    client.call_within(NAMES_WAIT, "GET", &path, None).await.unwrap_or_else(|error| {
        tracing::warn!(cause = error.cause(), "nomes dos provedores do OpenCode não vieram");
        Value::Null
    })
}

async fn client(runtime: &RuntimeRegistry) -> Result<hangar_opencode::client::Client, ModelError> {
    runtime.opencode_client().await.map_err(|error| coded(502, &error.code, &error.message))
}

/// Para o que não é de uma sessão. A pasta é a do Hangar: a do usuário inteira custaria caro ao OpenCode.
pub(crate) fn hangar_folder(st: &AppState) -> String { st.origins_home.join(".hangar").to_string_lossy().into_owned() }

/// Os modelos para uma sessão nova.
pub(crate) async fn catalog(st: &Arc<AppState>) -> Result<Value, ModelError> {
    let client = client(&*runtime(st)?).await?;
    let directory = hangar_folder(st);
    let models = models(&client, &directory).await?;
    let path = format!("/api/model/default?{}", hangar_opencode::client::directory_query(&directory));
    // Sem o padrão o app só não marca nenhum: a lista continua valendo.
    let default = client.call("GET", &path, None).await.ok().and_then(|answer| full_id(&answer["data"]));
    Ok(json!({"kind": "opencode", "reduced": false, "models": models, "default": default}))
}

/// Os modelos da pasta da sessão e o que ela usa agora.
pub(super) async fn read(st: &Arc<AppState>, row: &SessionRow) -> Result<Value, ModelError> {
    let runtime = runtime(st)?;
    let models = models(&client(&runtime).await?, row.cwd.as_deref().unwrap_or_default()).await?;
    let (current, effort) = match runtime.opencode_session(&row.name).await {
        Some((_, _, handle)) => {
            let view = handle.view().await.map_err(|error| coded(409, &error.code, &error.message))?;
            (view["current_model"].clone(), view["effort"].clone())
        }
        None => {
            let meta = runtime.opencode_meta(&row.name).await.map_err(|error| coded(409, &error.code, &error.message))?.unwrap_or_default();
            (meta["model"].clone(), meta["effort"].clone())
        }
    };
    Ok(json!({"models": models, "current": current, "effort": effort}))
}

/// Troca o modelo, o esforço ou os dois. Só modelo: o esforço volta ao padrão dele.
pub(super) async fn switch(st: &Arc<AppState>, row: &SessionRow, body: &Value) -> Result<Value, ModelError> {
    let asked = |field: &str| body[field].as_str().filter(|value| !value.is_empty());
    let (model, effort) = (asked("model"), asked("effort"));
    if model.is_none() && effort.is_none() {
        return Err(coded(422, "erro_model_effort_faltando", "informe model e/ou effort"));
    }
    let now = read(st, row).await?;
    let wanted = model.or(now["current"].as_str());
    let invalid = |message: &str| ModelError::coded(422, "opencode_model_invalid", message, json!({"model": wanted, "effort": effort}));
    offered(now["models"].as_array().map_or(&[], Vec::as_slice), wanted, effort).map_err(invalid)?;
    let runtime = runtime(st)?;
    runtime.opencode_awake(&row.name).await.map_err(|error| coded(409, &error.code, &error.message))?;
    let busy = || coded(409, "erro_sessao_ocupada", "a sessão está trocando de modo; tente de novo");
    let Some((pass, target)) = crate::session_write::enter_then_find(&runtime, &row.name, st.write_gate_wait).await.map_err(|_| busy())?
        .filter(|(_, target)| target.provider == "opencode") else {
        return Err(coded(409, "erro_sessao_parada", "a sessão não está aberta aqui"));
    };
    let crate::runtime::gateway::EntryHandle::Headless(handle) = &target.handle else { return Err(busy()) };
    let command = RuntimeCommand {
        operation_id: crate::mods::state::random_hex(16),
        kind: OperationKind::SetModel,
        payload: json!({"model": model, "effort": effort}),
    };
    let reply = tokio::time::timeout(SWITCH_WAIT, handle.command(command)).await
        .map_err(|_| coded(504, "erro_modelo_sem_confirmacao", "o OpenCode não respondeu à troca de modelo"))?
        .map_err(|error| coded(409, &error.code, &error.message))?;
    drop(pass);
    if reply.disposition != Disposition::Accepted {
        let detail = reply.payload["error"].as_str().unwrap_or("sem detalhe");
        return Err(coded(409, reply.payload["code"].as_str().unwrap_or("opencode_service_refused"), detail));
    }
    Ok(json!({"ok": true, "current": reply.payload["model"], "effort": reply.payload["effort"]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_key_of_a_model_never_leaves_the_server() {
        let answer = json!({"data": [
            {"id": "gpt-x", "providerID": "openai", "name": "GPT X", "enabled": true, "settings": {"apiKey": "segredo"},
                "variants": [{"id": "low", "settings": {"apiKey": "segredo"}}, {"id": "high"}]},
            {"id": "velho", "providerID": "openai", "name": "Velho", "enabled": false},
        ]});
        let providers = json!({"data": [{"id": "openai", "name": "OpenAI", "settings": {"apiKey": "segredo"}}]});
        assert_eq!(public(&answer, &providers), [json!({"id": "openai/gpt-x", "name": "GPT X", "efforts": ["low", "high"], "provider_name": "OpenAI", "free": false,
            "offer": {"provider": "openai", "provider_name": "OpenAI", "free": false, "same": "gptx", "family": "GPT", "family_order": 1, "released": 0, "price": null}})]);
        assert_eq!(public(&answer, &Value::Null)[0]["provider_name"], "openai", "sem o nome, fica o id");
    }

    #[test]
    fn a_model_out_of_the_list_or_without_the_effort_is_refused() {
        let models = [json!({"id": "openai/gpt-x", "efforts": ["low", "high"]}), json!({"id": "p/sem", "efforts": []})];
        assert!(offered(&models, Some("openai/gpt-x"), Some("high")).is_ok() && offered(&models, Some("p/sem"), None).is_ok());
        assert!(offered(&models, Some("openai/gpt-x"), Some("max")).is_err() && offered(&models, Some("p/sem"), Some("low")).is_err());
        assert!(offered(&models, Some("p/outro"), None).is_err() && offered(&models, None, None).is_err());
    }

    #[test]
    fn only_a_model_the_opencode_gives_away_is_free() {
        let model = |provider: &str, cost: Value| json!({"id": "m", "providerID": provider, "cost": cost});
        let zero = json!([{"input": 0, "output": 0}]);
        let answer = json!({"data": [model("opencode", zero.clone()), model("openai", zero), model("opencode", json!([{"input": 0, "output": 2}])), model("opencode", json!([]))]});
        assert_eq!(public(&answer, &Value::Null).iter().map(|one| one["free"] == true).collect::<Vec<_>>(), [true, false, false, false]);
    }

    #[test]
    fn the_same_model_is_recognized_across_providers_with_its_family_and_base_price() {
        let model = |provider: &str, name: &str| json!({"id": name, "providerID": provider, "name": name, "time": {"released": 1_798_000_000_000_i64},
            "cost": [{"tier": {"type": "context", "size": 200_000}, "input": 9, "output": 90}, {"input": 1.4, "output": 4.4}]});
        let mut gratis = model("opencode", "GLM-5.4 Free");
        gratis["cost"] = json!([{"input": 0, "output": 0}]);
        let answer = json!({"data": [model("opencode", "GLM-5.4"), model("venice", "GLM 5.4"), gratis, model("opencode", "GLM-5.4 Fast"),
            model("venice", "Obliteratus Kimi K3.1 Pro"), model("opencode", "Hy4.1 flash"), model("openai", "o3"),
            model("openrouter", "GLM 5.4 (free)"), model("openrouter", "Command R"), model("openrouter", "Command R+"),
            model("openrouter", "Qwen3 5B"), model("openrouter", "Qwen 35B")]});
        let found = public(&answer, &Value::Null);
        let of = |field: &str| found.iter().map(|one| one["offer"][field].clone()).collect::<Vec<_>>();
        assert_eq!(of("same")[..4], ["glm5.4", "glm5.4", "glm5.4", "glm5.4fast"]);
        assert_eq!(of("same")[7..], ["glm5.4free", "commandr", "commandr+", "qwen3-5b", "qwen35b"], "nomes parecidos de modelos diferentes não se juntam");
        assert_eq!(of("family")[..7], [json!("GLM"), json!("GLM"), json!("GLM"), json!("GLM"), json!("Kimi"), json!("Hy"), Value::Null]);
        assert_eq!((&of("price")[0], &of("released")[0]), (&json!([1.4, 4.4]), &json!(1_798_000_000_000_i64)));
    }
}
