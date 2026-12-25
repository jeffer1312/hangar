//! Leitura do diário nos testes: as linhas de agora e a espera por uma linha.
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

/// Diário real em pasta temporária para os testes do ciclo de vida.
pub async fn diag_sink() -> (super::DiagClient, Arc<tempfile::TempDir>) {
    let reports = Arc::new(tempfile::tempdir().unwrap());
    let diag = super::DiagClient::new().with_diary(Some(reports.path().to_owned()));
    (diag, reports)
}

pub fn rows(dir: &Path) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .flat_map(|path| {
            let raw = std::fs::read_to_string(path).unwrap();
            let complete = raw.rsplit_once('\n').map_or("", |(complete, _)| complete);
            complete
                .lines()
                .filter(|line| !line.is_empty())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect::<Vec<_>>()
        })
        .collect()
}

pub async fn wait_for(dir: &Path, predicate: impl Fn(&Value) -> bool) -> Vec<Value> {
    use notify::Watcher;
    let (tx, mut changes) = tokio::sync::mpsc::unbounded_channel();
    let mut watcher =
        notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let _ = tx.send(event);
        })
        .unwrap();
    watcher
        .watch(dir, notify::RecursiveMode::NonRecursive)
        .unwrap();
    // Teto generoso: só estoura se o diário travar; a espera é pelo aviso do sistema de arquivos.
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let found = rows(dir);
            if found.iter().any(&predicate) {
                return found;
            }
            changes
                .recv()
                .await
                .expect("a observação encerrou")
                .expect("a observação falhou");
        }
    })
    .await
    .expect("o evento não chegou ao diário local")
}
