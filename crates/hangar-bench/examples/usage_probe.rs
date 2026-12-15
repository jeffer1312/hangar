//! Prova manual do uso de uma execução sobre transcripts reais, com as tarifas da pasta do usuário:
//! `usage_probe claude=<caminho> codex=<caminho> claude-engine=<caminho> antigravity=<caminho>`.
//! Compila o mesmo `usage.rs` do crate, que é privado a ele.
#[allow(dead_code)]
#[path = "../src/usage.rs"]
mod usage;

mod suite {
    pub(crate) use hangar_bench::Harness;
}

use std::path::Path;

use hangar_bench::Harness;
use hangar_costs::pricing::{Pricing, default_dir};

fn main() {
    let pricing = Pricing::load(&default_dir());
    let mut failed = false;
    for item in std::env::args().skip(1) {
        let Some((kind, path)) = item.split_once('=') else {
            eprintln!("{item}: esperado <harness>=<caminho>");
            failed = true;
            continue;
        };
        let (harness, engine) = match kind {
            "claude" => (Harness::Claude, false),
            "claude-engine" => (Harness::Claude, true),
            "codex" => (Harness::Codex, false),
            "antigravity" => (Harness::Antigravity, false),
            other => {
                eprintln!("{other}: harness desconhecido (claude, claude-engine, codex, antigravity)");
                failed = true;
                continue;
            }
        };
        match usage::read(harness, Path::new(path), engine, &pricing) {
            Ok(usage) => println!("== {kind} {path}\n{}", serde_json::to_string_pretty(&usage).expect("uso serializável")),
            Err(error) => {
                eprintln!("{kind} {path}: {error}");
                failed = true;
            }
        }
    }
    if failed { std::process::exit(1); }
}
