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
    #[serde(skip_serializing_if = "Option::is_none")]
    inactive_reason: Option<InactiveReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InactiveReason {
    OrchestrationDisabled,
    WhatsappNotInstalled,
    ConnectNotLinked,
    NoPeersConfigured,
}

/// Entrada de ferramenta MCP para compor o inventário com peso no catálogo, disponibilidade e guia sob demanda.
#[derive(Debug, Clone)]
pub struct ToolEntry {
    pub tool: Value,
    pub inactive_reason: Option<InactiveReason>,
    pub load: Option<usize>,
}

#[derive(Deserialize)]
struct Metadata {
    name: String,
    description: String,
}

/// Estima tokens pelo mesmo critério usado no catálogo (4 caracteres por token, arredondando para cima).
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

fn tokens(text: &str) -> usize {
    estimate_tokens(text)
}

/// Cabeçalho e corpo do `SKILL.md`; o `---` de fechamento pode ser a última linha, sem corpo.
fn split_header(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start_matches('\u{feff}').strip_prefix("---\n")?;
    rest.split_once("\n---\n")
        .or_else(|| rest.strip_suffix("\n---").map(|header| (header, "")))
}

pub fn inventory(home: &Path, tools: &[(Value, Option<InactiveReason>)]) -> io::Result<Value> {
    let entries: Vec<ToolEntry> = tools
        .iter()
        .map(|(tool, inactive_reason)| ToolEntry {
            tool: tool.clone(),
            inactive_reason: *inactive_reason,
            load: None,
        })
        .collect();
    inventory_entries(home, &entries)
}

pub fn inventory_entries(home: &Path, tools: &[ToolEntry]) -> io::Result<Value> {
    let root = hangar_core::install_root::root(home)
        .ok_or_else(|| io::Error::other("Instalação do Hangar indisponível"))?;
    let mut skills = Vec::new();
    for entry in fs::read_dir(root.join("skills"))? {
        let entry = entry?;
        let path = entry.path().join("SKILL.md");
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
        let (header, body) = split_header(&text).ok_or_else(|| {
            io::Error::other(format!("Cabeçalho de skill inválido: {}", path.display()))
        })?;
        let meta: Metadata = serde_saphyr::from_str(header)
            .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
        let folder = entry.file_name();
        let folder = folder.to_string_lossy();
        let inactive_reason = (!hangar_optional_skills::skill_enabled(home, &folder)).then(|| {
            if hangar_optional_skills::WHATSAPP_SKILLS.contains(&folder.as_ref()) {
                InactiveReason::WhatsappNotInstalled
            } else {
                InactiveReason::OrchestrationDisabled
            }
        });
        skills.push(Item {
            name: meta.name,
            description: meta.description,
            details: body.to_owned(),
            catalog: tokens(header),
            load: Some(tokens(body)),
            inactive_reason,
        });
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    let tools: Vec<Item> = tools
        .iter()
        .map(|entry| Item {
            name: entry.tool["name"].as_str().unwrap_or_default().into(),
            description: entry.tool["description"].as_str().unwrap_or_default().into(),
            details: format!("{:#}", entry.tool),
            catalog: tokens(&entry.tool.to_string()),
            load: entry.load,
            inactive_reason: entry.inactive_reason,
        })
        .collect();
    Ok(serde_json::json!({"skills": skills, "tools": tools}))
}
