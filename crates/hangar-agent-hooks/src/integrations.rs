//! A linha `[hangar] Integrações` do `nav-hook`: as integrações que o agente pode chamar, lidas de
//! `~/.hangar/integrations-index.json` (contrato C6), que o servidor regrava. Só o arquivo: servidor fora do ar não
//! atrasa o prompt. Como a lista de sessões, no Claude vai inteira uma vez por conversa e depois só o que mudou.
use crate::{Context, sessions};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

const HEADER: &str = "[hangar] Integrações (sem @ = aqui; escrita pede aprovação salvo indicação; use integration_call/integration_tools): ";
/// Nome maior que isto sai cortado: a linha vai em todo prompt.
const NAME_CHARS: usize = 40;
const CHANGED: &str = "[hangar] Integrações mudaram (o resto segue igual)";

/// A linha deste prompt; `None` fora do prompt da pessoa, sem integração ou sem novidade para esta conversa.
pub(crate) fn text(stdin: &[u8], context: &Context) -> Option<String> {
    sessions::person_prompt(stdin)?;
    let entries = entries(&context.home.as_ref()?.join(".hangar"));
    sessions::unsent(stdin, context, crate::INTEGRATIONS_SENT, &entries, full, changes)
}

/// A linha inteira a partir da pasta `~/.hangar`, para quem não é hook (`who_am_i`).
pub fn line(hangar_dir: &Path) -> Option<String> {
    let entries = entries(hangar_dir);
    (!entries.is_empty()).then(|| full(&entries))
}

/// id → a entrada como o agente a lê. Arquivo ausente ou torto vale nenhuma integração.
fn entries(hangar_dir: &Path) -> BTreeMap<String, String> {
    let items = hangar_core::fs::read_replaced(&hangar_dir.join(crate::INTEGRATIONS_INDEX))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok())
        .unwrap_or_default();
    items.iter().filter_map(|item| {
        let id = item.get("id")?.as_str()?.trim();
        // Id fora do formato de slug não entra: ele vai cru para o contexto do agente.
        let valid = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'@' | b'-'));
        valid.then(|| (id.to_owned(), entry(id, item)))
    }).collect()
}

fn entry(id: &str, item: &Value) -> String {
    let field = |name: &str| item.get(name).and_then(Value::as_str).unwrap_or_default();
    // Nome com quebra de linha não parte a linha do contexto.
    let mut name = field("name").split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > NAME_CHARS {
        name = name.chars().take(NAME_CHARS - 1).chain(['…']).collect();
    }
    let mut notes = Vec::new();
    if !name.is_empty() && !id_says(id, &name) {
        notes.push(name.as_str());
    }
    notes.extend(match field("state") {
        "needs_login" => Some("precisa login"),
        "offline" => Some("fora do ar"),
        "error" => Some("com erro"),
        _ => None,
    });
    notes.extend(match field("writes") {
        "free" => Some("escrita livre"),
        "blocked" => Some("só leitura"),
        _ => None,
    });
    if notes.is_empty() { id.to_owned() } else { format!("{id} ({})", notes.join("; ")) }
}

/// O id já diz o nome (`google-gmail-app` e "Gmail"): repetir o nome só gastaria contexto.
fn id_says(id: &str, name: &str) -> bool {
    let id = id.to_lowercase();
    name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).all(|word| id.contains(word))
}

fn full(lines: &BTreeMap<String, String>) -> String {
    format!("{HEADER}{}", lines.values().map(String::as_str).collect::<Vec<_>>().join(", "))
}

fn changes(sent: &BTreeMap<String, String>, lines: &BTreeMap<String, String>) -> String {
    let changed: Vec<&str> = lines.iter().filter(|(id, line)| sent.get(*id) != Some(*line)).map(|(_, line)| line.as_str()).collect();
    let gone: Vec<&str> = sent.keys().filter(|id| !lines.contains_key(*id)).map(String::as_str).collect();
    let mut text = CHANGED.to_owned();
    if !changed.is_empty() {
        text.push_str(&format!(": {}", changed.join(", ")));
    }
    if !gone.is_empty() {
        text.push_str(&format!(". Saíram: {}", gone.join(", ")));
    }
    text
}
