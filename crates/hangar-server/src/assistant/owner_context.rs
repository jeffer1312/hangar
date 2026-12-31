//! O que o Assistente sabe do dono, para as vozes que falam com ele: a ligação do WhatsApp e a Voz ao vivo.
use serde_json::Value;

use crate::routes::AppState;

/// Notas da Memória que uma voz leva na abertura.
const MEMORY_MAX: usize = 12;
/// Teto de cada linha de pendência, nota ou memória.
const LINE_MAX: usize = 300;

/// Uma nota da Memória do Hangar: o id qualificado e o texto numa linha.
pub(crate) struct MemoryLine {
    pub(crate) id: String,
    pub(crate) text: String,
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
