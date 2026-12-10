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


#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    #[tokio::test]
    async fn one_monitor_per_session() {
        use crate::side::{Binding, Hubs, SideCtx, fake_monitors, IDLE_PANE};
        use crate::transcript::Provider;
        let dir = tempfile::tempdir().unwrap();
        let (spawn, count) = fake_monitors(IDLE_PANE);
        let ctx = SideCtx {
            watchers: Default::default(), hubs: Hubs::default(), locate: std::sync::Arc::new(crate::locate::Unavailable), monitors: Some(spawn), mods: Default::default(), runtime: Default::default(), queue_dir: None, problem_hold: std::time::Duration::ZERO, shown_problems: Default::default(),
            hub_idle_ttl: std::time::Duration::ZERO, diag: crate::diag::DiagClient::new() };
        let binding = |p| Binding { provider: p, jsonl: dir.path().join("a.jsonl"), key: "a".into(), headless: false, life: None };
        // Dono no celular, dono no desktop e o canal do convidado: um hub, um Monitor.
        let leases: Vec<_> = (0..3).map(|_| ctx.hubs.acquire("s", binding(Provider::Claude), &ctx)).collect();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let first = leases[0].hub.clone();
        drop(leases);
        assert!(first.monitor.lock().unwrap().is_none(),"o último assinante saiu: o Monitor para com o hub");
        let again = ctx.hubs.acquire("s", binding(Provider::Claude), &ctx);
        assert_eq!(count.load(Ordering::SeqCst), 2, "volta com o próximo assinante");
        // Codex com terminal não tem dono do estado no Rust.
        let _codex = ctx.hubs.acquire("c", binding(Provider::Codex), &ctx);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        // Claude e Codex sem terminal ganham um feed, e só um com vários assinantes.
        let _headless = ctx.hubs.acquire("h", binding(Provider::ClaudeHeadless), &ctx);
        assert_eq!(count.load(Ordering::SeqCst), 3);
        let feeds: Vec<_> = (0..2).map(|_| ctx.hubs.acquire("x", Binding { headless: true, ..binding(Provider::Codex) }, &ctx)).collect();
        assert_eq!(count.load(Ordering::SeqCst), 4);
        drop(feeds);
        drop(again);
    }
}
