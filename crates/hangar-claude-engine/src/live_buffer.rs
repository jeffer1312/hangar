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

/// A ferramenta ao vivo como os clientes a leem (`{"nome","input"}`): texto em outro formato derruba o chat deles.
pub fn live_tool_text(name: &str, input: &serde_json::Value) -> String {
    hangar_core::pycompat::pyjson::dumps(&serde_json::json!({"nome": name, "input": input}), false)
}
