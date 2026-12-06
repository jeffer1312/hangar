//! Conversa inteira ou resumo, por harness e pelo cwd que B planeja.
use std::path::Path;

use serde::Serialize;

use crate::manifest::Provider;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", content = "reason", rename_all = "snake_case")]
pub enum ConversationMode { Native, Summary(SummaryReason) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryReason {
    /// omp e Kimi gravam o caminho absoluto da pasta na identidade da conversa.
    OtherPath,
    /// Formato do Antigravity não documentado: a cópia não foi comprovada.
    UnprovenFormat,
}

/// `planned_cwd_there` é o cwd que a oferta de B devolve.
pub fn mode(provider: Provider, cwd_here: &Path, planned_cwd_there: &Path) -> ConversationMode {
    match provider {
        // Pi em outra pasta retoma pelo `--fork`, que dá id novo à conversa.
        Provider::Claude | Provider::Codex | Provider::Pi => ConversationMode::Native,
        Provider::Omp | Provider::Kimi if cwd_here == planned_cwd_there => ConversationMode::Native,
        Provider::Omp | Provider::Kimi => ConversationMode::Summary(SummaryReason::OtherPath),
        Provider::Antigravity => ConversationMode::Summary(SummaryReason::UnprovenFormat),
    }
}
