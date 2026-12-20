//! A interface do motor de voz da ligação do número de agente. A ponte do `/agente/chamada`
//! entrega ao motor o começo da ligação (com quem e em que modo), o que chega do WhatsApp e o fim;
//! o motor devolve a fala e pode desligar. Áudio em PCM s16 mono a 16 kHz nos dois sentidos.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::mpsc;

/// Taxa do áudio da ligação, nos dois sentidos.
pub const SAMPLE_RATE: u32 = 16_000;
/// Amostras de um quadro: 60 ms a 16 kHz.
pub const FRAME_SAMPLES: usize = 960;
/// Fala guardada à espera da vez de sair (960 ms). Passou disso, a mais antiga se perde: atraso
/// acumulado numa conversa é pior que um corte.
pub const MAX_QUEUED_FRAMES: usize = 16;

/// Quem ligou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallDirection {
    /// A pessoa ligou para o número de agente.
    Incoming,
    /// O número de agente ligou para o dono.
    Outgoing,
}

/// O contexto da voz, pela pessoa do outro lado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallMode {
    /// O dono: contexto completo.
    Owner,
    /// Outra pessoa da lista: modo recado, sem a memória, os dados e as ações do dono.
    Message,
}

/// O começo de uma ligação atendida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallStart {
    pub id: String,
    /// O JID da conversa direta com quem está do outro lado.
    pub with: String,
    pub direction: CallDirection,
    /// Por que o número de agente ligou; só na ligação feita por ele.
    pub reason: Option<String>,
    pub mode: CallMode,
}

/// Como a ligação acabou.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallEnd {
    /// Uma das pontas desligou.
    HungUp,
    /// A mídia do WhatsApp caiu.
    Dropped,
    /// O motor pediu para desligar.
    ByEngine,
    /// A ponte com o zap caiu ou parou; o zap desliga a ligação sem ela.
    Disconnected,
}

/// Um motor de voz (Gemini pelo agy, Codex...). Uma ligação por vez.
pub trait VoiceEngine: Send + Sync + 'static {
    /// A ligação foi atendida: a voz ouve e fala por `line` até [`VoiceEngine::ended`].
    fn started(&self, call: CallStart, line: CallLine);
    /// A ligação `id` acabou; o `heard` dela já fechou e a fala não sai mais.
    fn ended(&self, id: &str, end: CallEnd);
}

/// Os dois sentidos de uma ligação, do lado do motor.
pub struct CallLine {
    /// O que chega do WhatsApp, em quadros de [`FRAME_SAMPLES`]; fecha quando a ligação acaba.
    pub heard: mpsc::Receiver<Vec<i16>>,
    pub speech: Speech,
}

/// A fala do motor numa ligação. Clonar compartilha a mesma fila.
#[derive(Clone)]
pub struct Speech {
    inner: Arc<SpeechInner>,
}

struct SpeechInner {
    call_id: String,
    queue: Mutex<Queue>,
    hang_up: mpsc::UnboundedSender<String>,
}

#[derive(Default)]
struct Queue {
    samples: VecDeque<i16>,
    /// Chegou fala desde a última vez de sair: o pedaço menor que um quadro ainda pode crescer.
    fresh: bool,
    closed: bool,
}

impl Speech {
    pub(crate) fn new(call_id: String, hang_up: mpsc::UnboundedSender<String>) -> Self {
        Self { inner: Arc::new(SpeechInner { call_id, queue: Mutex::default(), hang_up }) }
    }

    /// Põe `pcm` na fila de saída, de qualquer tamanho; ela sai no ritmo real, um quadro a cada
    /// 60 ms.
    pub fn speak(&self, pcm: &[i16]) {
        let mut queue = self.queue();
        if queue.closed || pcm.is_empty() {
            return;
        }
        queue.samples.extend(pcm);
        queue.fresh = true;
        let excess = queue.samples.len().saturating_sub(MAX_QUEUED_FRAMES * FRAME_SAMPLES);
        if excess > 0 {
            queue.samples.drain(..excess);
            tracing::debug!("ligação {}: {excess} amostras da fala descartadas", self.inner.call_id);
        }
    }

    /// Descarta a fala que ainda não saiu (a pessoa interrompeu a voz).
    pub fn clear(&self) {
        let mut queue = self.queue();
        queue.samples.clear();
        queue.fresh = false;
    }

    /// Pede ao zap para desligar esta ligação.
    pub fn hang_up(&self) {
        // Sem quem receba, a ponte já caiu e o zap desliga sozinho.
        let _ = self.inner.hang_up.send(self.inner.call_id.clone());
    }

    /// O próximo quadro a sair: um inteiro, ou o resto completado com silêncio quando a fala parou.
    pub(crate) fn next_frame(&self) -> Option<Vec<i16>> {
        let mut queue = self.queue();
        let fresh = std::mem::replace(&mut queue.fresh, false);
        if queue.samples.len() >= FRAME_SAMPLES {
            return Some(queue.samples.drain(..FRAME_SAMPLES).collect());
        }
        if queue.samples.is_empty() || fresh {
            return None;
        }
        let mut frame: Vec<i16> = queue.samples.drain(..).collect();
        frame.resize(FRAME_SAMPLES, 0);
        Some(frame)
    }

    /// A ligação acabou: a fala que sobrou se perde e a nova não entra.
    pub(crate) fn close(&self) {
        let mut queue = self.queue();
        queue.closed = true;
        queue.samples.clear();
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.inner.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
