//! Testes de integração do runtime que não precisam do servidor: motores e filas, os agentes com terminal, a lista contra o
//! que o Python gravou, a leitura e o acompanhamento dos transcripts e o ambiente da bancada.
mod bench_env;
mod common;
mod contract_list;
mod list_bridge;
mod other_terminal;
mod runtime_codex;
mod runtime_contract;
mod runtime_quota;
mod stats_agents;
mod tail_agents;
mod terminal_runtime_tmux;

/// Grava um executável sem abrir a escrita neste processo (`install` faz a cópia): um filho de outro teste nascido nesse
/// instante herdaria o descritor de escrita, e rodar o arquivo daria "Text file busy" (ETXTBSY).
#[cfg(unix)]
pub fn write_executable(path: &std::path::Path, content: impl AsRef<[u8]>) {
    let source = path.with_extension("conteudo");
    std::fs::write(&source, content).unwrap();
    let status = std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(path).status().unwrap();
    assert!(status.success(), "install não gravou {}", path.display());
    std::fs::remove_file(&source).unwrap();
}
