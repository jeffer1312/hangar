//! A medida de contexto que o plugin manda, gravada ao lado do transcript da conversa.
use serde::Deserialize;
use serde_json::json;

use crate::interactions::InteractionBinding;
use super::ServiceError;

#[derive(Clone, Debug, Deserialize)]
pub struct MeasuredContext { pub used: u64, pub window: u64 }

/// Grava a medida no transcript da conversa vigente, com ou sem terminal. A vida é conferida antes e
/// depois da gravação; a lista só é invalidada quando as duas conferências batem com quem mediu.
pub async fn publish_context(registry: &crate::runtime::gateway::RuntimeRegistry, name: &str, binding: &InteractionBinding,
    context: MeasuredContext, invalidate: impl FnOnce()) -> Result<(), ServiceError> {
    let current = || async move { registry.context_transcript(name).await.map_err(|_| ServiceError("plugin_context_source_missing")) };
    let (live, transcript) = current().await?;
    if live != *binding { return Err(ServiceError("plugin_conversation_mismatch")); }
    let path = transcript.with_extension("context.json");
    let content = json!({"used":context.used,"window":context.window}).to_string();
    tokio::task::spawn_blocking(move || crate::runtime::queue::atomic_write(&path, content.as_bytes()))
        .await.map_err(|_| ServiceError("plugin_context_write_failed"))?.map_err(|_| ServiceError("plugin_context_write_failed"))?;
    if current().await? != (live, transcript) { return Err(ServiceError("plugin_conversation_mismatch")); }
    invalidate();
    Ok(())
}
