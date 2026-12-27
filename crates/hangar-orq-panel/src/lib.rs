//! Painel, consumo, contexto e linha do tempo das orquestrações.
#![forbid(unsafe_code)]

pub use hangar_core::orq_codec::{body, codec};
pub use hangar_orq::{markdown, plan, roles, runs, state, triage};

mod common;
pub use common::*;

pub mod consumption;
pub mod context;
pub mod panel;
pub mod snapshot;
pub mod timeline;

/// Leitores puros da CLI; stdin e stdout JSON conservam uma implementação para tela e ferramenta.
pub fn command(operation: &str, input: &serde_json::Value) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let home = input["home"]
        .as_str()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(home);
    let dir = std::path::Path::new(text(&input["directory"]));
    let pair = input["pair_directory"]
        .as_str()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join(".claude"))
                .join(".hangar-pair")
        });
    match operation {
        "roles-file" => {
            let gid = text(&input["gid"]);
            if !runs::valid_id(gid) {
                return Err("grupo inválido".into());
            }
            let path = pair.join(format!("regras-{gid}.md"));
            let (content, mtime) = read(&path).map_err(|e| e.to_string())?;
            Ok(json!({"path":path,"text":content,"mtime":mtime,"roles":roles::read(&content)}))
        }
        "identity" => context::identity(
            &home,
            text(&input["name"]),
            input["mux"].as_str().unwrap_or("tmux"),
        )
        .map(|v| json!(v)),
        "plan-tasks" => Ok(json!(plan::tasks(text(&input["text"])))),
        "events" => runs::lines(&dir.join("eventos.jsonl"), true)
            .map(|v| json!(v))
            .map_err(|e| e.to_string()),
        "triage" => {
            let (verdict, category) = triage::decide(text(&input["text"]));
            Ok(json!([verdict, category]))
        }
        "run-metadata" => Ok(plan::metadata(dir, text(&input["plan"]), &home)),
        _ => Err("operação de orquestração desconhecida".into()),
    }
}
