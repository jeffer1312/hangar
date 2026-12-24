// crates/hangar-server/src/locate.rs
//! Qual conversa é a de cada sessão: a descoberta do próprio Rust (a da lista do dono), sem ir ao
//! Python.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use hangar_api::session::SessionRow;

use crate::list::bridge::ListBridge;
use crate::transcript::InternalInfo;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A descoberta não respondeu (multiplexador fora, pastas ausentes) ou não sabe dizer se a sessão
/// existe; o código diz qual. "Não existe" é `Ok(None)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfoFailed(pub &'static str);

pub trait Locate: Send + Sync {
    fn info<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>>;
}

/// Descoberta que nunca responde: o hub sem ela fica na ligação com que nasceu (testes do hub).
pub struct Unavailable;

impl Locate for Unavailable {
    fn info<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>> {
        Box::pin(async { Err(InfoFailed("locate_unavailable")) })
    }
}

/// A mesma resposta sempre (testes de unidade).
#[cfg(test)]
pub struct Fixed(pub Option<InternalInfo>);

#[cfg(test)]
impl Locate for Fixed {
    fn info<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>> {
        Box::pin(async { Ok(self.0.clone()) })
    }
}

pub struct ListLocate {
    pub list: Arc<ListBridge>,
}

/// Uma rodada da lista travada (multiplexador, fatos do Python) não pendura `/history` e `/events`.
pub(crate) const LOCATE_TIMEOUT: Duration = Duration::from_secs(10);

impl Locate for ListLocate {
    fn info<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<InternalInfo>, InfoFailed>> {
        Box::pin(async move {
            tokio::time::timeout(LOCATE_TIMEOUT, self.find(name)).await.unwrap_or(Err(InfoFailed("locate_timeout")))
        })
    }
}

impl ListLocate {
    async fn find(&self, name: &str) -> Result<Option<InternalInfo>, InfoFailed> {
        let claude = self.list.env().dirs.as_ref().map(|d| d.claude.clone()).ok_or(InfoFailed("list_dirs_missing"))?;
        let row = self.list.find_row(name).await.map_err(|e| InfoFailed(e.code))?;
        Ok(row.map(|row| info_of(&row, &claude)))
    }
}

pub fn info_of(row: &SessionRow, claude: &Path) -> InternalInfo {
    let provider = if row.provider == "claude" && row.headless { "claude-headless".to_owned() } else { row.provider.clone() };
    InternalInfo {
        provider,
        jsonl: row.jsonl.as_ref().map(PathBuf::from),
        session_key: row.jsonl.as_deref().map(session_key).unwrap_or_default(),
        history: serde_json::json!({"queue": queue_path(claude, &row.name)}),
        // No OpenCode o ator é o mesmo com o terminal aberto: abrir o pane não religa o chat.
        headless: row.provider == "opencode" || matches!(row.provider.as_str(), "codex" | "antigravity") && row.headless,
        lifecycle_id: row.lifecycle_id.clone(),
        cwd: row.cwd.as_deref().filter(|c| !c.is_empty()).map(PathBuf::from),
    }
}

pub use hangar_transcript::session_key;

/// `PromptQueue(name).path`: `<config do Claude>/.hangar-queue/<nome sanitizado>.jsonl`.
pub fn queue_path(claude: &Path, name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '-' }).collect();
    claude.join(".hangar-queue").join(format!("{safe}.jsonl"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_path_sanitizes_like_the_python_queue() {
        assert_eq!(queue_path(Path::new("/c"), "par externo/1"), Path::new("/c/.hangar-queue/par-externo-1.jsonl"));
        assert_eq!(queue_path(Path::new("/c"), "a.b_c-d"), Path::new("/c/.hangar-queue/a.b_c-d.jsonl"));
    }

    #[test]
    fn headless_claude_gets_the_adapter_key() {
        let row: SessionRow = serde_json::from_value(serde_json::json!({"name": "s", "provider": "claude", "headless": true,
            "jsonl": "/c/projects/p/k.jsonl"})).unwrap();
        let info = info_of(&row, Path::new("/c"));
        assert_eq!((info.provider.as_str(), info.headless, info.session_key.as_str()), ("claude-headless", false, "k"));
        let codex: SessionRow = serde_json::from_value(serde_json::json!({"name": "c", "provider": "codex", "headless": true})).unwrap();
        let info = info_of(&codex, Path::new("/c"));
        assert!(info.headless && info.jsonl.is_none() && info.session_key.is_empty());
    }
}
