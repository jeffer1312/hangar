//! O que aconteceu com cada comando, na origem: é daqui que sai quem termina antes. Sem os argumentos em texto.
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::protocol::FailReason;

/// Acima disto o arquivo perde a metade mais velha.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Segundos desde 1970.
    pub at: f64,
    pub machine: String,
    /// Resumo do projeto e do comando: o mesmo comando dá o mesmo valor.
    pub command: String,
    /// Do pedido até o pacote chegar.
    pub sent_secs: f64,
    /// Do pacote ao resultado.
    pub ran_secs: f64,
    pub there: Option<i32>,
    /// Quando o comando se repetiu aqui.
    pub here: Option<i32>,
    pub reason: Option<FailReason>,
    /// O que a máquina instalou para o comando rodar.
    pub installed: Vec<String>,
    /// O código mudou na origem enquanto rodava.
    pub changed: bool,
}

pub fn command_key(origin: &str, cwd_rel: &str, argv: &[String]) -> String {
    let text = serde_json::to_string(&(origin, cwd_rel, argv)).unwrap_or_default();
    hangar_core::ids::sha256_hex(text.as_bytes())[..16].to_owned()
}

pub fn append(home: &Path, entry: &Entry) -> io::Result<()> {
    let path = crate::base_dir(home).join("history.jsonl");
    let _lock = hangar_core::fs::lock_file_with_parent(&path.with_extension("lock"))?;
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
        let text = std::fs::read_to_string(&path)?;
        let lines: Vec<&str> = text.lines().collect();
        let kept: String = lines[lines.len() / 2..].iter().map(|line| format!("{line}\n")).collect();
        hangar_core::fs::atomic_write(&path, kept.as_bytes())?;
    }
    let mut line = serde_json::to_vec(entry).map_err(io::Error::other)?;
    line.push(b'\n');
    std::fs::File::options().create(true).append(true).open(&path)?.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_command_has_the_same_key_and_no_argument_is_written() {
        let argv = |name: &str| vec!["cargo".to_owned(), "test".into(), name.into()];
        assert_eq!(command_key("o", "", &argv("segredo")), command_key("o", "", &argv("segredo")));
        assert_ne!(command_key("o", "", &argv("a")), command_key("o", "", &argv("b")));
        let home = tempfile::tempdir().unwrap();
        let entry = Entry { machine: "b".into(), command: command_key("o", "", &argv("segredo")), there: Some(0), ..Entry::default() };
        for _ in 0..2 { append(home.path(), &entry).unwrap(); }
        let text = std::fs::read_to_string(crate::base_dir(home.path()).join("history.jsonl")).unwrap();
        assert!(!text.contains("segredo"));
        assert_eq!(text.lines().map(|line| serde_json::from_str::<Entry>(line).unwrap()).collect::<Vec<_>>(), [entry.clone(), entry]);
    }
}
