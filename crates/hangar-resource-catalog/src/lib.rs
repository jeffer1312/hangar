//! Inventário das skills distribuídas com a instalação e das ferramentas do MCP Hangar.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, io, path::Path};

#[derive(Serialize)]
pub struct Item {
    name: String,
    description: String,
    details: String,
    catalog: usize,
    load: Option<usize>,
}

#[derive(Deserialize)]
struct Metadata {
    name: String,
    description: String,
}

fn tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Cabeçalho e corpo do `SKILL.md`; o `---` de fechamento pode ser a última linha, sem corpo.
fn split_header(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start_matches('\u{feff}').strip_prefix("---\n")?;
    rest.split_once("\n---\n").or_else(|| rest.strip_suffix("\n---").map(|header| (header, "")))
}

pub fn inventory(home: &Path, tools: &[Value]) -> io::Result<Value> {
    let root = hangar_core::install_root::root(home)
        .ok_or_else(|| io::Error::other("Instalação do Hangar indisponível"))?;
    let mut skills = Vec::new();
    for entry in fs::read_dir(root.join("skills"))? {
        let path = entry?.path().join("SKILL.md");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text.replace("\r\n", "\n"),
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    || e.kind() == io::ErrorKind::NotADirectory =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        let (header, body) = split_header(&text)
            .ok_or_else(|| io::Error::other(format!("Cabeçalho de skill inválido: {}", path.display())))?;
        let meta: Metadata = serde_saphyr::from_str(header)
            .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
        skills.push(Item {
            name: meta.name,
            description: meta.description,
            details: body.to_owned(),
            catalog: tokens(header),
            load: Some(tokens(body)),
        });
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    let tools: Vec<Item> = tools
        .iter()
        .map(|tool| Item {
            name: tool["name"].as_str().unwrap_or_default().into(),
            description: tool["description"].as_str().unwrap_or_default().into(),
            details: format!("{tool:#}"),
            catalog: tokens(&tool.to_string()),
            load: None,
        })
        .collect();
    Ok(serde_json::json!({"skills": skills, "tools": tools}))
}
