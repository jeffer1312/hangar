//! As respostas do registro das sessões às contas.
use super::gateway::RuntimeRegistry;
use crate::accounts::{AccountKey, UsageFacts, runtime::AccountRuntime};
use futures_util::future::BoxFuture;
use serde_json::Value;

impl AccountRuntime for RuntimeRegistry {
    fn account_usage<'a>(&'a self, key: &'a AccountKey) -> BoxFuture<'a, UsageFacts> {
        Box::pin(RuntimeRegistry::account_usage(self, key))
    }
    fn drain_codex_pool<'a>(&'a self, account_home: &'a std::path::Path) -> BoxFuture<'a, ()> {
        Box::pin(RuntimeRegistry::drain_codex_pool(self, account_home))
    }
    fn refresh_hooks<'a>(&'a self, key: &'a AccountKey) -> BoxFuture<'a, Value> {
        Box::pin(RuntimeRegistry::refresh_hooks(self, key))
    }
    fn codex_working<'a>(&'a self, key: &'a AccountKey) -> BoxFuture<'a, bool> {
        Box::pin(RuntimeRegistry::codex_working(self, key))
    }
}
