//! Conversa inteira ou resumo, por harness e pelo cwd que B planeja.
use std::path::Path;

use serde::Serialize;

use crate::manifest::AgentProvider;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", content = "reason", rename_all = "snake_case")]
pub enum ConversationMode { Native, Summary(SummaryReason) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryReason {
    /// omp e Kimi gravam o caminho absoluto da pasta na identidade da conversa.
    OtherPath,
    /// Formato do Antigravity não documentado, e conversa do OpenCode no banco dele: não há cópia comprovada.
    UnprovenFormat,
    /// A conversa passa do que a outra máquina recebe.
    TooBig,
    /// A versão de lá não recebe pacote grande.
    PeerOutdated,
    /// Não há espaço em disco lá.
    NoSpace,
}

/// `planned_cwd_there` é o cwd que a oferta de B devolve.
pub fn mode(provider: AgentProvider, cwd_here: &Path, planned_cwd_there: &Path) -> ConversationMode {
    match provider {
        // Pi em outra pasta retoma pelo `--fork`, que dá id novo à conversa.
        AgentProvider::Claude | AgentProvider::Codex | AgentProvider::Pi => ConversationMode::Native,
        AgentProvider::Omp | AgentProvider::Kimi if cwd_here == planned_cwd_there => ConversationMode::Native,
        AgentProvider::Omp | AgentProvider::Kimi => ConversationMode::Summary(SummaryReason::OtherPath),
        AgentProvider::Antigravity | AgentProvider::OpenCode => ConversationMode::Summary(SummaryReason::UnprovenFormat),
    }
}
