//! Integração da captura do servidor com o monitor de terminal.
use crate::terminal_control::{CaptureRequest, TerminalPool};

pub use hangar_terminal_monitor::{
    CaptureFailed, Exit, FileFacts, Frame, HOOK_GRACE, LoopInfo, Monitor, OBSERVATION_FAILED,
    PERMISSION_FAILED, POLL, RoundFacts, Sources, wall_now,
};

/// Captura em processo pelo `TerminalPool` (cliente `-C`), sem HTTP.
pub struct PoolCapture { pool: TerminalPool, request: CaptureRequest }

impl PoolCapture {
    /// `binding` é o session-id da conversa; `target` o pane do agente ou `=nome:`.
    pub fn new(pool: TerminalPool, name: &str, binding: &str, target: String) -> Self {
        Self::with_consumer(pool, format!("monitor:{name}"), name, binding, target)
    }

    /// Consumidor próprio: quem solta o vínculo ao terminar não pode ser o do `Monitor` vivo da sessão,
    /// que dividiria o mesmo observador.
    pub fn with_consumer(pool: TerminalPool, consumer: String, name: &str, binding: &str, target: String) -> Self {
        let request = CaptureRequest { consumer, name: name.to_owned(), provider: "claude".into(),
            binding: binding.to_owned(), target, started: 0.0, lines: 200, colors: false, join: false };
        Self { pool, request }
    }

    pub async fn capture(&self) -> Result<Frame, CaptureFailed> {
        match self.pool.capture(self.request.clone()).await {
            Ok(r) => Ok(Frame { text: r.text, analysis: r.analysis }),
            Err(e) => Err(CaptureFailed { code: e.0.to_owned(), attempt: self.pool.failure_attempts(&self.request, &e).await }),
        }
    }

    /// Leitura rápida da tela-sombra em memória, sem comandos tmux em regime permanente.
    pub async fn capture_shadow(&self) -> Result<Frame, CaptureFailed> {
        match self.pool.capture_shadow(self.request.clone()).await {
            Ok(r) => Ok(Frame { text: r.text, analysis: r.analysis }),
            Err(e) => Err(CaptureFailed { code: e.0.to_owned(), attempt: self.pool.failure_attempts(&self.request, &e).await }),
        }
    }

    pub async fn subscribe(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.pool.subscribe(&self.request).await
    }

    pub async fn release(&self) {
        if let Err(e) = self.pool.release(&self.request.consumer).await {
            tracing::warn!(session = self.request.name.as_str(), code = e.0, "estado: liberar a observação falhou");
        }
    }
}
