//! O que o Assistente sabe do dono, para as vozes que falam com ele: a ligação do WhatsApp e a Voz ao vivo.
use std::sync::Arc;

use chrono::{DateTime, Utc};
use hangar_api::assistant::{Pending, Settings};
use serde_json::Value;

use super::with_store;
use crate::routes::AppState;

/// Pendências que uma voz leva na abertura, das mais velhas.
const PENDINGS_MAX: usize = 20;
/// Notas da Memória que uma voz leva na abertura.
const MEMORY_MAX: usize = 12;
/// Teto de cada linha de pendência, nota ou memória.
const LINE_MAX: usize = 300;

/// Uma nota da Memória do Hangar: o id qualificado e o texto numa linha.
pub(crate) struct MemoryLine {
    pub(crate) id: String,
    pub(crate) text: String,
}

/// As pendências abertas do dono; ilegíveis, nenhuma.
pub(crate) async fn open_pendings(st: &Arc<AppState>, now: DateTime<Utc>) -> Vec<Pending> {
    match with_store(st, move |store| store.tracked_pendings(now)).await {
        // A entrega ainda no prazo não pede nada: o dono nem a viu.
        Ok(pendings) => pendings.into_iter().filter(|pending| !pending.owed.as_ref().is_some_and(|owed| owed.held)).collect(),
        Err(error) => {
            tracing::warn!(code = error.code, detail = ?error.detail, "pendências ilegíveis; a conversa falada segue sem elas");
            Vec::new()
        }
    }
}

/// As instruções, as notas, as pendências e a memória do dono. `keys`: cada pendência com a key, para a voz que as fecha.
pub(crate) fn facts(settings: &Settings, pendings: &[Pending], keys: bool, memory: &[String]) -> String {
    let mut out = String::new();
    let instructions = settings.instructions.trim();
    if !instructions.is_empty() {
        out.push_str(&format!("\n\nInstruções do dono, para seguir:\n{instructions}"));
    }
    if !settings.notes.is_empty() {
        out.push_str("\n\nNotas que ele pediu para lembrar:");
        for note in &settings.notes {
            out.push_str(&format!("\n- {}", clip(&note.text)));
        }
    }
    if !pendings.is_empty() {
        out.push_str("\n\nPendências abertas dele:");
        for pending in pendings.iter().take(PENDINGS_MAX) {
            let late = if pending.owed.is_some() { " ficou de entregar a ele e não entregou" } else { "" };
            let who = pending.who.as_deref().map(|who| format!(" ({}{late})", clip(who))).unwrap_or_default();
            let key = if keys { format!("[{}] ", clip(&pending.key)) } else { String::new() };
            out.push_str(&format!("\n- {key}{}{who}: {}", clip(&pending.title), clip(&pending.why)));
        }
    }
    if !memory.is_empty() {
        out.push_str("\n\nO que a Memória do Hangar diz dele:");
        for line in memory {
            out.push_str(&format!("\n- {line}"));
        }
    }
    out
}

/// As notas da Memória do Hangar (Pessoal e Conhecimento), uma linha cada; desligada ou ilegível, nenhuma.
pub(crate) async fn memory_lines(st: &AppState) -> Vec<MemoryLine> {
    let found = match super::memory::search(st.hangar_dir.clone(), String::new(), MEMORY_MAX).await {
        Ok(found) => found,
        Err(error) => {
            tracing::debug!(%error, "memória fora da conversa falada com o dono");
            return Vec::new();
        }
    };
    let text = |note: &Value, key: &str| note.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
    found["notes"].as_array().into_iter().flatten().filter_map(|note| {
        let title = text(note, "title")?;
        let line = match text(note, "snippet").or_else(|| text(note, "body")) {
            Some(body) => clip(&format!("{title}: {body}")),
            None => clip(&title),
        };
        Some(MemoryLine { id: text(note, "id").unwrap_or_default(), text: line })
    }).collect()
}

/// Uma linha com no máximo `LINE_MAX` caracteres.
pub(crate) fn clip(text: &str) -> String {
    super::call::excerpt(text, LINE_MAX)
}
