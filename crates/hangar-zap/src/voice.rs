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
/// Fala guardada à espera da vez de sair (10 s). Passou disso, a mais antiga se perde: o teto só
/// impede a fila de crescer sem fim, e quem corta a fala na interrupção é o [`Speech::clear`].
pub const MAX_QUEUED_FRAMES: usize = 167;
/// Quadros mandados além do da vez quando o zap está sem nenhum: cobrem um tique atrasado e ficam
/// abaixo dos 5 que o zap guarda do agente.
const LEAD_FRAMES: u32 = 2;
/// Quadros do agente que o zap guarda (300 ms): o desligar espera que eles toquem.
const ZAP_HELD_FRAMES: u32 = 5;
/// Períodos sem fala nova até a sobra menor que um quadro sair completada com silêncio (420 ms): o
/// motor fala em pedaços que não fecham quadro, e o silêncio no meio da fala picota a voz.
const TAIL_WAIT_PERIODS: u32 = 7;
/// Teto da espera do desligar (10 s): o motor que não para de falar não pendura a ligação.
const HANG_UP_CEILING_PERIODS: u32 = 167;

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
///
/// `started` e `ended` rodam dentro da ponte, que não lê nem fala enquanto eles não voltam: o
/// trabalho demorado (abrir o motor, ler o contexto) vai para uma tarefa à parte.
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

#[cfg(feature = "test-support")]
impl CallLine {
    /// Uma linha fora da ponte, para testar um motor: o `Sender` faz o papel do WhatsApp e a `Speech` devolvida é a mesma
    /// fila da linha.
    #[must_use]
    pub fn standalone() -> (Self, mpsc::Sender<Vec<i16>>, Speech) {
        let (heard_tx, heard) = mpsc::channel(16);
        let speech = Speech::new();
        (Self { heard, speech: speech.clone() }, heard_tx, speech)
    }
}

/// A fala do motor numa ligação. Clonar compartilha a mesma fila.
#[derive(Clone)]
pub struct Speech {
    inner: Arc<SpeechInner>,
}

struct SpeechInner {
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    samples: VecDeque<i16>,
    /// Quadros que o zap ainda guarda do que já saiu, pela conta do compasso.
    held: u32,
    /// Períodos desde a última fala nova.
    idle: u32,
    /// O motor disse que a fala acabou: a sobra sai sem esperar.
    finished: bool,
    hang_up: HangUp,
    /// Amostras perdidas no teto, para o aviso no fim da ligação.
    dropped: usize,
    closed: bool,
}

#[derive(Default)]
enum HangUp {
    #[default]
    No,
    /// Pedido há \`since\` períodos; a fila está vazia há \`quiet\`.
    Asked { since: u32, quiet: u32 },
    Sent,
}

/// O que um tique do compasso manda ao zap.
pub(crate) struct Tick {
    pub frames: Vec<Vec<i16>>,
    pub hang_up: bool,
}

impl Speech {
    pub(crate) fn new() -> Self {
        Self { inner: Arc::new(SpeechInner { queue: Mutex::default() }) }
    }

    /// Põe \`pcm\` na fila de saída, de qualquer tamanho; ela sai no ritmo real, um quadro a cada
    /// 60 ms.
    pub fn speak(&self, pcm: &[i16]) {
        let mut queue = self.queue();
        if queue.closed || pcm.is_empty() {
            return;
        }
        queue.samples.extend(pcm);
        queue.idle = 0;
        queue.finished = false;
        let excess = queue.samples.len().saturating_sub(MAX_QUEUED_FRAMES * FRAME_SAMPLES);
        if excess > 0 {
            queue.samples.drain(..excess);
            queue.dropped += excess;
        }
    }

    /// A fala acabou: o pedaço menor que um quadro sai no próximo tique, completado com silêncio.
    /// Sem isso ele sai depois de 420 ms sem fala nova.
    pub fn finish(&self) {
        let mut queue = self.queue();
        if !queue.closed && !queue.samples.is_empty() {
            queue.finished = true;
        }
    }

    /// Descarta a fala que ainda não saiu (a pessoa interrompeu a voz).
    pub fn clear(&self) {
        let mut queue = self.queue();
        queue.samples.clear();
        queue.finished = false;
    }

    /// Pede ao zap para desligar esta ligação depois que a fala na fila tocar (até 10 s).
    pub fn hang_up(&self) {
        let mut queue = self.queue();
        if matches!(queue.hang_up, HangUp::No) {
            queue.hang_up = HangUp::Asked { since: 0, quiet: 0 };
        }
    }

    /// O motor pediu para desligar ([`Speech::hang_up`]).
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn hang_up_requested(&self) -> bool {
        !matches!(self.queue().hang_up, HangUp::No)
    }

    /// As amostras na fila que ainda não saíram.
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn queued(&self) -> usize {
        self.queue().samples.len()
    }

    /// Passaram \`periods\` períodos de 60 ms: os quadros que o zap já tocou voltam, até ele ter o da
    /// vez e mais [\`LEAD_FRAMES\`].
    pub(crate) fn on_tick(&self, periods: u32) -> Tick {
        let mut guard = self.queue();
        let queue = &mut *guard;
        queue.held = queue.held.saturating_sub(periods);
        queue.idle = queue.idle.saturating_add(periods);
        let mut frames = Vec::new();
        while queue.held <= LEAD_FRAMES {
            let frame: Vec<i16> = if queue.samples.len() >= FRAME_SAMPLES {
                queue.samples.drain(..FRAME_SAMPLES).collect()
            } else if !queue.samples.is_empty() && (queue.finished || queue.idle >= TAIL_WAIT_PERIODS) {
                let mut tail: Vec<i16> = queue.samples.drain(..).collect();
                tail.resize(FRAME_SAMPLES, 0);
                tail
            } else {
                break;
            };
            queue.held += 1;
            frames.push(frame);
        }
        if queue.samples.is_empty() {
            queue.finished = false;
        }
        let silent = frames.is_empty() && queue.samples.is_empty();
        let hang_up = match &mut queue.hang_up {
            HangUp::Asked { since, quiet } => {
                *since = since.saturating_add(periods);
                *quiet = if silent { quiet.saturating_add(periods) } else { 0 };
                *quiet >= ZAP_HELD_FRAMES || *since >= HANG_UP_CEILING_PERIODS
            }
            HangUp::No | HangUp::Sent => false,
        };
        if hang_up {
            queue.hang_up = HangUp::Sent;
        }
        Tick { frames, hang_up }
    }

    /// A ligação acabou: a fala que sobrou se perde e a nova não entra. Devolve as amostras que o
    /// teto descartou na ligação.
    pub(crate) fn close(&self) -> usize {
        let mut queue = self.queue();
        queue.closed = true;
        queue.samples.clear();
        queue.dropped
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.inner.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
