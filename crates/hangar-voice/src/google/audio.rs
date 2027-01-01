//! O som da voz do Google no servidor, entre o aparelho (WebRTC) e o `agy`: a fala dela sai no ritmo real por uma fila, e a
//! dele vai ao `agy` na hora. O `agy` nem sempre obedece à interrupção nem avisa que ela houve: com ele falando por cima, a
//! fila cai aqui e a fala dela fica muda até ele se calar.
use crate::organizer::MIC_VOICE_LEVEL;
use hangar_webrtc::Port;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use tokio::sync::watch;

/// A taxa do microfone do `agy` e da fala dele depois de descer.
pub const RATE: u32 = 16_000;
const SAMPLES_PER_MS: usize = RATE as usize / 1000;
/// Um quadro do Opus.
const PERIOD: Duration = Duration::from_millis(20);
/// Quadros atrasados que o laço de mídia recupera de uma vez: mais que isso sairia como rajada.
const MAX_BEHIND: Duration = Duration::from_millis(40);
/// Fala na fila além disto é de um `agy` que disparou; a mais velha se perde.
const QUEUE_MAX: usize = 120 * RATE as usize;
/// O começo da resposta que se guarda para transcrever: é nele que a voz diz o que fez.
const ANSWER_MAX: usize = 30 * RATE as usize;

/// Voz seguida que conta como fala: tosse e batida na mesa são mais curtas.
const SPEECH: Duration = Duration::from_millis(300);
/// Pausa entre sílabas que não recomeça a conta.
const SYLLABLE_GAP: Duration = Duration::from_millis(250);
/// Silêncio dele que devolve a vez à voz: menor que o começo da resposta mais rápida dela.
const RELEASE: Duration = Duration::from_millis(500);
/// Quanto depois do último quadro a voz ainda conta como falando: os quadros têm buraco entre um e outro.
const STILL_PLAYING: Duration = Duration::from_millis(300);

/// O tempo desde um instante fixo qualquer; o teste troca pelo relógio dele.
pub type AudioClock = Box<dyn Fn() -> Duration + Send + Sync>;
type ToVoice = Box<dyn Fn(Vec<i16>) + Send + Sync>;

/// A fala dele por cima da voz.
#[derive(Default)]
struct BargeIn { voiced: Duration, last: Option<Duration>, holding: bool }

impl BargeIn {
    fn heard(&mut self, level: f32, took: Duration, now: Duration) {
        if level < MIC_VOICE_LEVEL { return; }
        if self.last.is_none_or(|at| now.saturating_sub(at) > SYLLABLE_GAP) { self.voiced = Duration::ZERO; }
        self.last = Some(now);
        self.voiced += took;
    }
    fn speaking(&self, now: Duration) -> bool {
        self.voiced >= SPEECH && self.last.is_some_and(|at| now.saturating_sub(at) <= SYLLABLE_GAP)
    }
    /// A voz tem de ficar calada agora.
    fn holds(&mut self, now: Duration) -> bool {
        if self.holding && self.last.is_none_or(|at| now.saturating_sub(at) >= RELEASE) { self.holding = false; }
        self.holding
    }
}

/// O que a voz disse desde a última retirada, só em memória. `began` e `ended`: há quanto tempo.
pub(super) struct Answer { pub(super) pcm: Vec<i16>, pub(super) began: Duration, pub(super) ended: Duration }

struct Spoken { pcm: Vec<i16>, began: Duration, ended: Duration }

#[derive(Default)]
struct State { queue: VecDeque<i16>, played: Option<Duration>, barge: BargeIn, spoken: Option<Spoken>,
    /// O som mais forte dele e o da voz desde a última leitura, para o diário.
    peaks: (f32, f32) }

pub struct CallAudio {
    clock: AudioClock,
    state: Mutex<State>,
    to_voice: OnceLock<ToVoice>,
    /// Sobe a cada quadro de fala dele.
    speech: watch::Sender<u64>,
}

impl CallAudio {
    pub fn new() -> Arc<Self> {
        let start = std::time::Instant::now();
        Self::with_clock(Box::new(move || start.elapsed()))
    }

    pub fn with_clock(clock: AudioClock) -> Arc<Self> {
        Arc::new(Self { clock, state: Mutex::default(), to_voice: OnceLock::new(), speech: watch::channel(0).0 })
    }

    /// Para onde vai o que ele fala; vale a primeira ligação.
    pub fn connect(&self, to_voice: impl Fn(Vec<i16>) + Send + Sync + 'static) { let _ = self.to_voice.set(Box::new(to_voice)); }

    /// Muda a cada quadro de fala dele, nunca com ruído curto.
    pub fn speech(&self) -> watch::Receiver<u64> { self.speech.subscribe() }

    /// A fala da voz, a [`RATE`], em pedaços de qualquer tamanho.
    pub fn speak(&self, pcm: &[i16]) {
        let now = (self.clock)();
        let mut state = self.lock();
        if state.barge.holds(now) { return; }
        let spoken = state.spoken.get_or_insert_with(|| Spoken { pcm: Vec::new(), began: now, ended: now });
        spoken.ended = now;
        let room = ANSWER_MAX.saturating_sub(spoken.pcm.len()).min(pcm.len());
        spoken.pcm.extend_from_slice(&pcm[..room]);
        state.queue.extend(pcm);
        let excess = state.queue.len().saturating_sub(QUEUE_MAX);
        state.queue.drain(..excess);
    }

    /// O que a voz disse até aqui, que deixa de ficar guardado.
    pub(super) fn take_answer(&self) -> Option<Answer> {
        let now = (self.clock)();
        self.lock().spoken.take().map(|s| Answer { pcm: s.pcm, began: now.saturating_sub(s.began), ended: now.saturating_sub(s.ended) })
    }

    /// Há quanto tempo chegou o último pedaço da resposta guardada.
    pub(super) fn answer_age(&self) -> Option<Duration> {
        let now = (self.clock)();
        self.lock().spoken.as_ref().map(|s| now.saturating_sub(s.ended))
    }

    /// O `agy` disse que ele a interrompeu.
    pub fn clear(&self) { self.lock().queue.clear(); }

    /// O que o aparelho mandou, a [`RATE`].
    fn hear(&self, pcm: Vec<i16>) {
        if pcm.is_empty() { return; }
        let now = (self.clock)();
        let took = Duration::from_millis((pcm.len() / SAMPLES_PER_MS) as u64);
        let heard = level(&pcm);
        let speaking = {
            let mut state = self.lock();
            state.peaks.0 = state.peaks.0.max(heard);
            state.barge.heard(heard, took, now);
            let speaking = state.barge.speaking(now);
            let voice_on = !state.queue.is_empty() || state.played.is_some_and(|at| now.saturating_sub(at) <= STILL_PLAYING);
            if speaking && voice_on {
                state.barge.holding = true;
                state.queue.clear();
            }
            speaking
        };
        if speaking { self.speech.send_modify(|n| *n += 1); }
        if let Some(to_voice) = self.to_voice.get() { to_voice(pcm); }
    }

    /// O próximo quadro da fala, completado com silêncio.
    fn next(&self, frame: &mut [f32]) {
        let now = (self.clock)();
        let mut state = self.lock();
        let ready = state.queue.len().min(frame.len());
        let said: Vec<i16> = state.queue.drain(..ready).collect();
        for (out, sample) in frame.iter_mut().zip(&said) { *out = f32::from(*sample) / 32_768.0; }
        frame[ready..].fill(0.0);
        if ready > 0 {
            state.peaks.1 = state.peaks.1.max(level(&said));
            state.played = Some(now);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }
}

/// A força do som, de 0 a 1.
fn level(pcm: &[i16]) -> f32 {
    let sum: f64 = pcm.iter().map(|s| (f64::from(*s) / 32_768.0).powi(2)).sum();
    (sum / pcm.len() as f64).sqrt() as f32
}

/// A ponta do servidor no par com o aparelho. Cada aparelho que assume ganha uma, sobre o mesmo [`CallAudio`].
pub struct DevicePort { audio: Arc<CallAudio>, covered: Duration }

impl DevicePort {
    pub fn new(audio: Arc<CallAudio>) -> Self { Self { audio, covered: Duration::ZERO } }
}

impl Port for DevicePort {
    fn rate(&self) -> u32 { RATE }

    /// Um quadro a cada 20 ms do relógio, com ou sem fala: o par cai sem quadro nenhum.
    fn fill_frame(&mut self, frame: &mut [f32]) -> bool {
        let now = (self.audio.clock)();
        if now < self.covered { return false; }
        self.covered = self.covered.max(now.saturating_sub(MAX_BEHIND)) + PERIOD;
        self.audio.next(frame);
        true
    }

    fn play(&mut self, samples: &[f32]) {
        self.audio.hear(samples.iter().map(|s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16).collect());
    }

    fn levels(&self) -> (f32, f32) { std::mem::take(&mut self.audio.lock().peaks) }

    fn connected(&mut self) { self.covered = (self.audio.clock)(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// 20 ms.
    const FRAME: usize = 320;
    const LOUD: f32 = 0.2;

    struct Line { now: Arc<AtomicU64>, audio: Arc<CallAudio>, port: DevicePort, to_voice: Arc<Mutex<Vec<i16>>> }

    impl Line {
        fn new() -> Self {
            let now = Arc::new(AtomicU64::new(0));
            let read = now.clone();
            let audio = CallAudio::with_clock(Box::new(move || Duration::from_millis(read.load(Ordering::SeqCst))));
            let to_voice = Arc::new(Mutex::new(Vec::new()));
            let sink = to_voice.clone();
            audio.connect(move |pcm| sink.lock().unwrap().extend(pcm));
            let mut port = DevicePort::new(audio.clone());
            port.connected();
            Self { now, audio, port, to_voice }
        }
        /// `frames` quadros de 20 ms em que ele fala com força `level`; volta o que o aparelho ouviu da voz.
        fn pass(&mut self, frames: usize, level: f32) -> Vec<f32> {
            let mut out = Vec::new();
            for _ in 0..frames {
                self.port.play(&[level; FRAME]);
                let mut frame = [0.0; FRAME];
                while self.port.fill_frame(&mut frame) { out.extend(frame); }
                self.now.fetch_add(20, Ordering::SeqCst);
            }
            out
        }
    }

    fn sounding(samples: &[f32]) -> usize { samples.iter().filter(|s| **s != 0.0).count() }

    #[test]
    fn the_voice_leaves_in_real_time_even_when_it_arrives_all_at_once() {
        let mut line = Line::new();
        line.audio.speak(&[1_000; 10 * FRAME]);
        let first = line.pass(4, 0.0);
        assert_eq!((first.len(), sounding(&first)), (4 * FRAME, 4 * FRAME), "80 ms do relógio são quatro quadros");
        let rest = line.pass(8, 0.0);
        assert_eq!((rest.len(), sounding(&rest)), (8 * FRAME, 6 * FRAME), "acabada a fala, silêncio no mesmo ritmo");
    }

    #[test]
    fn the_answer_is_kept_from_its_start_up_to_the_limit_and_leaves_when_taken() {
        let mut line = Line::new();
        assert!(line.audio.take_answer().is_none() && line.audio.answer_age().is_none());
        line.audio.speak(&[1; FRAME]);
        line.pass(50, 0.0);
        line.audio.speak(&vec![2; ANSWER_MAX]);
        line.pass(100, 0.0);
        assert_eq!(line.audio.answer_age(), Some(Duration::from_secs(2)));
        let answer = line.audio.take_answer().unwrap();
        assert_eq!((answer.began, answer.ended), (Duration::from_secs(3), Duration::from_secs(2)));
        assert_eq!((answer.pcm.len(), answer.pcm[0], answer.pcm[FRAME]), (ANSWER_MAX, 1, 2));
        assert!(line.audio.take_answer().is_none());
    }

    #[test]
    fn talking_over_the_voice_cuts_the_queue_and_mutes_it_until_he_stops() {
        let mut line = Line::new();
        line.audio.speak(&[1_000; 200 * FRAME]);
        assert!(sounding(&line.pass(5, 0.0)) > 0);
        line.pass(16, LOUD);
        line.audio.speak(&[1_000; 50 * FRAME]);
        assert_eq!(sounding(&line.pass(10, LOUD)), 0, "a fila caiu e o resto da resposta antiga não entra");
        line.pass(26, 0.0);
        line.audio.speak(&[1_000; 2 * FRAME]);
        assert_eq!(sounding(&line.pass(3, 0.0)), 2 * FRAME, "calado há mais de 500 ms, a resposta nova sai inteira");
        assert_eq!(line.to_voice.lock().unwrap().len(), 60 * FRAME, "o que ele falou foi todo ao agy");
    }

    #[test]
    fn the_levels_tell_the_loudest_sound_of_each_side_since_the_last_reading() {
        let mut line = Line::new();
        assert_eq!(line.port.levels(), (0.0, 0.0));
        line.audio.speak(&[8_192; FRAME]);
        line.pass(1, LOUD);
        line.pass(3, 0.0);
        let (heard, said) = line.port.levels();
        assert!((heard - LOUD).abs() < 0.001 && (said - 0.25).abs() < 0.001, "{heard} {said}");
        assert_eq!(line.port.levels(), (0.0, 0.0));
    }

    #[test]
    fn a_short_noise_neither_mutes_the_voice_nor_counts_as_speech() {
        let mut line = Line::new();
        let speech = line.audio.speech();
        line.audio.speak(&[1_000; 100 * FRAME]);
        line.pass(8, LOUD);
        assert_eq!(sounding(&line.pass(10, 0.0)), 10 * FRAME);
        assert!(!speech.has_changed().unwrap());
        line.pass(20, LOUD);
        assert!(speech.has_changed().unwrap(), "voz seguida é fala");
    }

    #[test]
    fn an_interruption_told_by_the_agy_empties_the_queue_and_lets_the_new_speech_in() {
        let mut line = Line::new();
        line.audio.speak(&[1_000; 100 * FRAME]);
        line.audio.clear();
        line.audio.speak(&[1_000; FRAME]);
        assert_eq!(sounding(&line.pass(3, 0.0)), FRAME);
    }
}
