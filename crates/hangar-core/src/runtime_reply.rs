//! Tipos de resultado usados pelos condutores do runtime.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition { Accepted, Deferred, Rejected, Unknown }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeReply {
    pub operation_id: String,
    pub disposition: Disposition,
    pub payload: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub code: String,
    pub message: String,
}

impl RuntimeError {
    pub fn new(code: &str, message: &str) -> Self {
        Self { code: code.to_owned(), message: message.to_owned() }
    }
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for RuntimeError {}

/// Código do aviso e a frase dele, por ação recusada numa sessão do Claude. O app traduz pelo código.
pub type ClaudeAction = (&'static str, &'static str);
pub const CLAUDE_MODE: ClaudeAction = ("erro_troca_modo", "não troquei de modo");
pub const CLAUDE_RELOAD: ClaudeAction = ("erro_recarregar", "não recarreguei");
pub const CLAUDE_RESUME: ClaudeAction = ("erro_retomar", "não retomei a conversa");
