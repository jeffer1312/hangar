//! O registro do runtime como a classificação da lista o vê.
use std::sync::Arc;

use futures_util::future::BoxFuture;
use hangar_interactions::InteractionBinding;

use super::gateway::RuntimeRegistry;
use super::protocol::RuntimeError;
use super::terminal::TerminalTarget;
use crate::list::classify::PaneRuntime;

impl PaneRuntime for RuntimeRegistry {
    fn hand_opened<'a>(&'a self, name: &'a str) -> BoxFuture<'a, bool> { Box::pin(RuntimeRegistry::hand_opened(self, name)) }

    fn interaction_binding<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<InteractionBinding, RuntimeError>> {
        Box::pin(self.interaction_binding_readonly(name))
    }

    fn terminal_target<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<TerminalTarget>, RuntimeError>> {
        Box::pin(RuntimeRegistry::terminal_target(self, name))
    }

    fn adopt_claude_terminal<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), RuntimeError>> {
        Box::pin(RuntimeRegistry::adopt_claude_terminal(self, name))
    }

    fn plugin(&self) -> Result<Arc<hangar_plugin_state::Store>, RuntimeError> { RuntimeRegistry::plugin(self).cloned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `claude` aberto à mão: sem entrada e sem falha guardada, o vínculo não existe e isso não é problema.
    #[tokio::test]
    async fn a_session_without_entry_is_hand_opened() {
        let registry: Arc<dyn PaneRuntime> = Arc::new(RuntimeRegistry::new("i".into()));
        assert!(registry.hand_opened("s").await);
        assert_eq!(registry.interaction_binding("s").await.unwrap_err().code, "runtime_binding");
    }
}
