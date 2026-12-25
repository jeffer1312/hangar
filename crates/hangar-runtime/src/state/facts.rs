//! Leitura do plugin no runtime do servidor.
use std::time::Instant;

pub use hangar_terminal_monitor::facts::{
    ALIVE, Dead, FactsStore, PLUGIN_STATE, PluginFacts, PluginState, Push, QUESTION, Question,
    Received, SNAPSHOT_REFRESH, StateFacts, UNAVAILABLE, plugin_surfaces, preserve_cards, project_plugin_state,
};

#[derive(Clone)]
pub struct PluginReading {
    pub binding: crate::interactions::InteractionBinding,
    pub facts: Result<PluginFacts, String>,
}

pub async fn plugin_reading(registry: &crate::runtime::gateway::RuntimeRegistry, name: &str) -> Result<PluginReading, String> {
    let binding = registry.interaction_binding_readonly(name).await.map_err(|error| error.code)?;
    let facts = registry.plugin().map_err(|error| error.code.clone()).and_then(|store| {
        store.facts(&binding, Instant::now()).map_err(|error| error.0.to_owned())
    }).and_then(|facts| serde_json::from_value(facts).map_err(|_| "plugin_facts_invalid".into()));
    let current = registry.interaction_binding_readonly(name).await.map_err(|error| error.code)?;
    if current != binding { return Err("erro_interacao_desatualizada".into()); }
    Ok(PluginReading { binding, facts })
}
