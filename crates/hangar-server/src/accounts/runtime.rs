//! O que as contas perguntam às sessões vivas. Quem as executa fica acima deste módulo e responde pelo trait.
use super::{AccountKey, UsageFacts};
use futures_util::future::BoxFuture;
use serde_json::Value;

/// Sem quem responda (`None` em quem chama), os fatos de uso ficam incompletos: nunca provam que a conta está livre.
pub trait AccountRuntime: Send + Sync {
    /// As sessões que usam a conta. Leitura pura: quem pergunta já pode segurar a exclusividade.
    fn account_usage<'a>(&'a self, key: &'a AccountKey) -> BoxFuture<'a, UsageFacts>;
    /// Encerra os processos aquecidos da conta Codex que não têm sessão.
    fn drain_codex_pool<'a>(&'a self, account_home: &'a std::path::Path) -> BoxFuture<'a, ()>;
    /// Recarrega a aprovação dos hooks nas sessões Codex da conta.
    fn refresh_hooks<'a>(&'a self, key: &'a AccountKey) -> BoxFuture<'a, Value>;
    /// Alguma sessão Codex da conta com turno em andamento.
    fn codex_working<'a>(&'a self, key: &'a AccountKey) -> BoxFuture<'a, bool>;
}

/// Servidor de pé sem nenhuma sessão, para os testes das contas.
#[cfg(all(test, unix))]
pub(crate) struct Idle;

#[cfg(all(test, unix))]
impl AccountRuntime for Idle {
    fn account_usage<'a>(&'a self, _: &'a AccountKey) -> BoxFuture<'a, UsageFacts> {
        Box::pin(async { UsageFacts { complete: true, ..Default::default() } })
    }
    fn drain_codex_pool<'a>(&'a self, _: &'a std::path::Path) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    fn refresh_hooks<'a>(&'a self, _: &'a AccountKey) -> BoxFuture<'a, Value> { Box::pin(async { serde_json::json!([]) }) }
    fn codex_working<'a>(&'a self, _: &'a AccountKey) -> BoxFuture<'a, bool> { Box::pin(async { false }) }
}
