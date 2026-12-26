//! A lista do Rust contra as entradas e saídas gravadas do Python (`gen_list.py`), tique a tique.
//! Um módulo por parte da lista; as funções de teste mantêm o nome que o plano cita.

mod context;
mod current_tool;
mod plan;
mod markers;
mod other;
mod reply;
mod state;

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

const ROOT: &str = "⟦ROOT⟧";
const ROOT_SAN: &str = "⟦ROOT_SAN⟧";

/// `registry.sanitize_cwd` para a pasta do caso (sempre absoluta, sem separador final).
fn sanitize(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn real(s: &str, root: &Path) -> String {
    let r = &root.to_str().unwrap().replace('\\', "/");
    s.replace(ROOT_SAN, &sanitize(r)).replace(ROOT, r)
}

fn set_mtime(path: &Path, epoch: f64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs_f64(epoch)).unwrap();
}

/// Aplica as operações `fs` de um tique; `real` troca os marcadores do golden pela pasta do caso.
fn apply_fs(ops: &Value, at: f64, real: impl Fn(&str) -> String) {
    for op in ops.as_array().into_iter().flatten() {
        let path = PathBuf::from(real(op["path"].as_str().unwrap()));
        match op["op"].as_str().unwrap() {
            "mkdir" => std::fs::create_dir_all(&path).unwrap(),
            "rm" if path.is_dir() => std::fs::remove_dir_all(&path).unwrap(),
            "rm" => std::fs::remove_file(&path).unwrap(),
            "write" => {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, real(op["text"].as_str().unwrap())).unwrap();
                set_mtime(&path, op["mtime"].as_f64().unwrap_or(at));
            }
            "touch" => set_mtime(&path, op["mtime"].as_f64().unwrap()),
            other => panic!("operação desconhecida {other}"),
        }
    }
}
