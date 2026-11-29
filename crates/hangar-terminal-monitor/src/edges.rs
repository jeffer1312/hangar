//! Bordas de entrega e sugestão do estado observado.
use hangar_api::state::StateEvent;

/// Problema que veio do runtime, e não da observação nem dos fatos.
pub fn is_runtime_problem(code: &str) -> bool { code == "runtime_falhou" || code.starts_with("terminal_input_") || code.starts_with("limit_switch_") }

/// O pane aceita texto livre: fora de pergunta e de menu.
pub fn deliverable(event: &StateEvent) -> bool {
    !matches!(event.state.as_str(), "awaiting_input" | "dead") && !event.overlay
}

/// Memória das bordas, que sobrevive ao `/clear`: a sugestão e a entrega não são da conversa.
#[derive(Default)]
pub struct Edges { suggestion: String, deliverable: bool }

impl Edges {
    /// A sugestão mudou desde a última que saiu. `None`: fato desconhecido, nada muda.
    pub fn suggestion(&mut self, now: Option<&str>) -> Option<String> {
        let now = now.filter(|s| *s != self.suggestion)?;
        self.suggestion = now.to_owned();
        Some(self.suggestion.clone())
    }

    /// Subiu a borda de entregável. Começa em falso: o primeiro estado entregável depois de nascer
    /// também entrega (o que ficou na fila durante um reinício).
    pub fn deliverable(&mut self, event: &StateEvent) -> bool {
        let now = deliverable(event);
        let edge = now && !self.deliverable;
        self.deliverable = now;
        edge
    }
}
