//! O que a sessão morta deixou no nome: fila, `then` e loop.
use std::path::Path;

/// A fila que a sessão morta deixou no nome (a projeção `.hangar-queue/<nome>.jsonl`, que o Rust lê
/// no histórico), o vínculo `then` dela (`.hangar-chain/<nome>.json`) e o loop: a nova não os herda.
pub fn forget_queue(claude_base: &Path, name: &str) -> std::io::Result<()> {
    // O loop que não saiu não segura a limpeza da fila e do `then`; o erro dele volta no fim.
    let looped = crate::loops::store::Store::new(claude_base).forget(name);
    let projection = hangar_transcript::location::queue_path(claude_base, name);
    let chain = claude_base.join(".hangar-chain").join(projection.file_name().unwrap_or_default()).with_extension("json");
    for path in [projection.with_extension("jsonl.tmp"), projection, chain.with_extension("json.tmp"), chain] {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    looped
}
