//! A ferramenta em curso lida do transcript, para a linha da lista. A redução ao rótulo é do `hangar-api`: o app a
//! repete com os eventos da conversa aberta.
use std::io;
use std::path::Path;

pub use hangar_api::current_tool::{current_tool, pending};
pub use hangar_api::session::{CurrentTool, ToolFamily};

use crate::Provider;

/// Cauda lida do transcript: a chamada em curso fica no fim, e um transcript longo pesa megabytes.
pub const TAIL: u64 = 256 * 1024;

/// A ferramenta em curso no fim do transcript, pelo leitor do agente. Chamada antes do começo da cauda não aparece.
pub fn pending_in_transcript(provider: Provider, jsonl: &Path) -> io::Result<Option<CurrentTool>> {
    Ok(pending(&crate::history::tail_events(provider, jsonl, TAIL)?))
}
