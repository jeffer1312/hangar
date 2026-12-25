//! Acúmulo de prévia e apresentação da ferramenta em andamento.
#[derive(Default)]
pub struct LiveBuffer {
    text: String,
    last: Option<f64>,
    dirty: bool,
    blocked: bool,
    visible: bool,
}

impl LiveBuffer {
    pub fn append(&mut self, piece: &str, now: f64) -> Option<String> {
        if piece.is_empty() || self.blocked { return None; }
        self.text.push_str(piece);
        self.dirty = true;
        if self.last.is_none_or(|last| now + 1e-9 >= last + 0.15) { self.flush(now) } else { None }
    }
    pub fn flush(&mut self, now: f64) -> Option<String> {
        if !self.dirty || self.blocked { return None; }
        self.dirty = false; self.last = Some(now); self.visible = !self.text.is_empty();
        Some(self.text.clone())
    }
    pub fn tick(&mut self, now: f64) -> Option<String> {
        if self.deadline().is_some_and(|deadline| now + 1e-9 >= deadline) { self.flush(now) } else { None }
    }
    pub fn clear(&mut self) -> Option<String> {
        self.text.clear(); self.last = None; self.dirty = false; self.blocked = false;
        if std::mem::take(&mut self.visible) { Some(String::new()) } else { None }
    }
    /// Fim normal do bloco: limpa e devolve o texto inteiro, inclusive o rabo que ainda esperava o próximo envio.
    pub fn finish(&mut self) -> Option<String> {
        let text = std::mem::take(&mut self.text);
        self.clear();
        (!text.is_empty()).then_some(text)
    }
    pub fn block(&mut self) { self.clear(); self.blocked = true; }
    pub fn unblock(&mut self) { if self.blocked { self.clear(); } }
    pub fn deadline(&self) -> Option<f64> { if self.dirty && !self.blocked { self.last.map(|last|last+0.15) } else { None } }
}

/// Publicação do fim de um bloco: o texto sai vazio, como sempre, e o completo vai em `ended`, que o ator guarda para o
/// feed não perder o rabo.
pub fn ended_payload(session: &str, ended: String) -> serde_json::Value {
    serde_json::json!({"session": session, "text": "", "ended": ended, "md": true, "full": true, "vivo": true})
}

const LIVE_TOOL_TEXT_LIMIT: usize = 8_000;

/// A ferramenta ao vivo como os clientes a leem (`{"nome","input"}`): texto em outro formato derruba o chat deles.
/// Arquivo inteiro escrito pela ferramenta não vai ao vivo: fica o rabo, e o definitivo vem do transcript.
pub fn live_tool_text(name: &str, mut input: serde_json::Value) -> String {
    keep_tail(&mut input);
    hangar_core::pycompat::pyjson::dumps(&serde_json::json!({"nome": name, "input": input}), false)
}

fn keep_tail(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            if let Some((start, _)) = text.char_indices().rev().nth(LIVE_TOOL_TEXT_LIMIT - 1).filter(|(start, _)| *start > 0) {
                *text = format!("[…] {}", &text[start..]);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(keep_tail),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(keep_tail),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[test]
    fn a_giant_live_input_keeps_only_the_end() {
        let big = format!("{}fim", "é".repeat(50_000));
        let sent: Value = serde_json::from_str(&super::live_tool_text("Write", json!({"file_path": "/a.txt", "content": big, "edits": [{"new_string": big}]}))).unwrap();
        assert_eq!((sent["nome"].as_str(), sent["input"]["file_path"].as_str()), (Some("Write"), Some("/a.txt")));
        for text in [&sent["input"]["content"], &sent["input"]["edits"][0]["new_string"]] {
            let text = text.as_str().unwrap();
            assert!(text.starts_with("[…] é") && text.ends_with("éfim") && text.chars().count() < 8_100, "{}", text.chars().count());
        }
        let limit = "a".repeat(8_000);
        let whole: Value = serde_json::from_str(&super::live_tool_text("Write", json!({"content": limit}))).unwrap();
        assert_eq!(whole["input"]["content"], limit);
    }
}
