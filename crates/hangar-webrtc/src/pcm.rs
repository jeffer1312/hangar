//! A ponta do servidor: o PCM s16 mono de uma ligação, na taxa dela, que o Opus codifica e decodifica sem reamostrar.
use crate::Port;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};

/// O tempo desde um instante fixo qualquer; o teste troca pelo relógio dele.
pub type PortClock = Box<dyn Fn() -> Duration + Send>;

/// Um quadro do Opus.
const PERIOD: Duration = Duration::from_millis(20);
/// Áudio da ligação mandado além do relógio que ainda adia o silêncio: cobre um quadro de 60 ms do WhatsApp atrasado.
/// Mais que isso atrasaria o silêncio que mostra à OpenAI o fim da fala.
const MAX_AHEAD: Duration = Duration::from_millis(120);
/// Silêncio atrasado que ainda se recupera: depois de o laço travar, rajada de silêncio só atrasa.
const MAX_BEHIND: Duration = PERIOD;

/// O que chega por `heard` vai à OpenAI; o que ela fala sai por `speak`, na taxa da ligação. Sem áudio da ligação, vai
/// silêncio no ritmo do relógio: o zap só manda quando há áudio, e o par cai depois de 5 s sem quadro.
pub struct PcmPort<S: FnMut(&[i16])> {
    rate: u32,
    heard: Receiver<Vec<i16>>,
    speak: S,
    pending: Vec<f32>,
    clock: PortClock,
    /// Até onde, no relógio, o que já foi à OpenAI cobre.
    covered: Duration,
    closed: bool,
}

impl<S: FnMut(&[i16])> PcmPort<S> {
    pub fn new(rate: u32, heard: Receiver<Vec<i16>>, speak: S) -> Self {
        let start = Instant::now();
        Self::with_clock(rate, heard, speak, Box::new(move || start.elapsed()))
    }

    pub fn with_clock(rate: u32, heard: Receiver<Vec<i16>>, speak: S, clock: PortClock) -> Self {
        Self { rate, heard, speak, pending: Vec::new(), clock, covered: Duration::ZERO, closed: false }
    }

    fn take_heard(&mut self) {
        loop {
            match self.heard.try_recv() {
                Ok(pcm) => self.pending.extend(pcm.iter().map(|s| f32::from(*s) / 32_768.0)),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => { self.closed = true; return; }
            }
        }
    }
}

impl<S: FnMut(&[i16])> Port for PcmPort<S> {
    fn rate(&self) -> u32 { self.rate }

    fn fill_frame(&mut self, frame: &mut [f32]) -> bool {
        self.take_heard();
        let now = (self.clock)();
        // O áudio da ligação sai na hora, sem esperar o relógio.
        if self.pending.len() >= frame.len() {
            frame.copy_from_slice(&self.pending[..frame.len()]);
            self.pending.drain(..frame.len());
            self.covered = (self.covered.max(now) + PERIOD).min(now + MAX_AHEAD);
            return true;
        }
        if self.closed || now < self.covered { return false; }
        // A sobra de um pedaço já atrasado sai completada com silêncio.
        let partial = self.pending.len();
        frame[..partial].copy_from_slice(&self.pending);
        frame[partial..].fill(0.0);
        self.pending.clear();
        self.covered = self.covered.max(now.saturating_sub(MAX_BEHIND)) + PERIOD;
        true
    }

    fn play(&mut self, samples: &[f32]) {
        let pcm: Vec<i16> = samples.iter().map(|s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16).collect();
        if !pcm.is_empty() { (self.speak)(&pcm); }
    }

    // Como o aparelho, que limpa o microfone ao conectar: o que se juntou antes é velho.
    fn connected(&mut self) {
        while self.heard.try_recv().is_ok() {}
        self.pending.clear();
        self.covered = (self.clock)();
    }

    fn closed(&self) -> bool { self.closed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FRAME, RATE, peer::codec};
    use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};

    const LINE: u32 = 16_000;
    const AMPLITUDE: f64 = 10_000.0;
    /// Um quadro de 20 ms a 16 kHz.
    const LINE_FRAME: usize = 320;

    fn tone(hz: f64, rate: u32, samples: usize) -> Vec<i16> {
        (0..samples).map(|n| (AMPLITUDE * (std::f64::consts::TAU * hz * n as f64 / f64::from(rate)).sin()).round() as i16).collect()
    }

    /// A amplitude do componente em `hz`, pela transformada de Fourier nesse ponto.
    fn amplitude_at(samples: &[f64], hz: f64, rate: u32) -> f64 {
        let (re, im) = samples.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, s)| {
            let phase = std::f64::consts::TAU * hz * n as f64 / f64::from(rate);
            (re + s * phase.cos(), im - s * phase.sin())
        });
        2.0 * re.hypot(im) / samples.len() as f64
    }

    fn rms(samples: &[f64]) -> f64 { (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt() }

    /// O relógio do teste, em milissegundos.
    fn clock() -> (Arc<AtomicU64>, PortClock) {
        let now = Arc::new(AtomicU64::new(0));
        let read = now.clone();
        (now, Box::new(move || Duration::from_millis(read.load(Ordering::SeqCst))))
    }

    fn port() -> (tokio::sync::mpsc::Sender<Vec<i16>>, Arc<Mutex<Vec<i16>>>, Arc<AtomicU64>, PcmPort<impl FnMut(&[i16])>) {
        let (heard_tx, heard) = tokio::sync::mpsc::channel(64);
        let spoken = Arc::new(Mutex::new(Vec::new()));
        let sink = spoken.clone();
        let (now, clock) = clock();
        let mut port = PcmPort::with_clock(LINE, heard, move |pcm: &[i16]| sink.lock().unwrap().extend_from_slice(pcm), clock);
        port.connected();
        (heard_tx, spoken, now, port)
    }

    /// Os quadros que a ponta tem agora para a OpenAI.
    fn frames<S: FnMut(&[i16])>(port: &mut PcmPort<S>) -> Vec<Vec<f32>> {
        let mut frame = vec![0f32; port.rate() as usize / 50];
        std::iter::from_fn(|| port.fill_frame(&mut frame).then(|| frame.clone())).collect()
    }

    #[test]
    fn line_audio_reaches_openai_with_its_tone() {
        let (heard, _spoken, _now, mut port) = port();
        for chunk in tone(200.0, LINE, 16_000).chunks(960) { heard.try_send(chunk.to_vec()).unwrap(); }
        let (mut encoder, _) = codec(port.rate()).unwrap();
        // Do lado da OpenAI, o Opus a 48 kHz.
        let mut openai = opus_rs::OpusDecoder::new(48_000, 1).unwrap();
        let (mut packet, mut decoded, mut received) = (vec![0u8; 1500], vec![0f32; FRAME * 2], Vec::new());
        for frame in frames(&mut port) {
            let len = encoder.encode(&frame, frame.len(), &mut packet).unwrap();
            let n = openai.decode(&packet[..len], FRAME, &mut decoded).unwrap();
            received.extend(decoded[..n].iter().map(|s| f64::from(*s) * 32_768.0));
        }
        assert!((received.len() as i64 - 48_000).abs() <= 960, "1 s chega como 1 s: {}", received.len());
        // Passado o começo do codec, o tom de 200 Hz chega com a força dele.
        let level = amplitude_at(&received[4_800..43_200], 200.0, RATE);
        assert!((AMPLITUDE * 0.8..AMPLITUDE * 1.2).contains(&level), "200 Hz chegou com {level}");
    }

    /// Um tom que a OpenAI fala, pelo Opus dela a 48 kHz, até a ligação; volta o que a ligação ouviu passado o começo.
    fn openai_says(hz: f64) -> Vec<f64> {
        let (_heard, spoken, _now, mut port) = port();
        let mut openai = opus_rs::OpusEncoder::new(48_000, 1, opus_rs::Application::Audio).unwrap();
        let (_, mut decoder) = codec(port.rate()).unwrap();
        let (mut packet, mut decoded) = (vec![0u8; 1500], vec![0f32; FRAME * 2]);
        let speech: Vec<f32> = tone(hz, RATE, 48_000).iter().map(|s| f32::from(*s) / 32_768.0).collect();
        for frame in speech.chunks(FRAME) {
            let len = openai.encode(frame, FRAME, &mut packet).unwrap();
            let n = decoder.decode(&packet[..len], FRAME, &mut decoded).unwrap();
            port.play(&decoded[..n]);
        }
        let heard: Vec<f64> = spoken.lock().unwrap().iter().map(|s| f64::from(*s)).collect();
        assert!((heard.len() as i64 - 16_000).abs() <= 320, "1 s sai como 1 s a 16 kHz: {}", heard.len());
        heard[1_600..14_400].to_vec()
    }

    #[test]
    fn openai_speech_reaches_the_line_without_folding_above_8_khz() {
        let voice = openai_says(200.0);
        let level = amplitude_at(&voice, 200.0, LINE);
        assert!((AMPLITUDE * 0.8..AMPLITUDE * 1.2).contains(&level), "200 Hz chegou com {level}");
        // 10 kHz não cabe a 16 kHz; reamostrado sem filtro, voltaria como 6 kHz com a força inteira.
        let folded = rms(&openai_says(10_000.0));
        assert!(folded < AMPLITUDE * 0.05, "10 kHz rebatido com força {folded}");
    }

    #[test]
    fn without_line_audio_silence_goes_by_the_clock_and_line_audio_goes_at_once() {
        let (heard, _spoken, now, mut port) = port();
        let at = |ms: u64| now.store(ms, Ordering::SeqCst);
        let silent = |frames: &[Vec<f32>]| frames.iter().flatten().all(|s| *s == 0.0);
        // Ao conectar e a cada 20 ms, um quadro de silêncio; entre eles, nada.
        let mut sent = Vec::new();
        for ms in (0..=100).step_by(10) {
            at(ms);
            sent.extend(frames(&mut port));
        }
        assert_eq!(sent.len(), 6, "de 0 a 100 ms, seis quadros de 20 ms");
        assert!(silent(&sent) && sent.iter().all(|frame| frame.len() == LINE_FRAME));

        // 60 ms de áudio chegam: saem na hora, mesmo com o silêncio já mandado até 120 ms.
        heard.try_send(vec![1_000; 960]).unwrap();
        let line = frames(&mut port);
        assert_eq!(line.len(), 3, "60 ms são três quadros");
        assert!(line.iter().flatten().all(|s| (s - 1_000.0 / 32_768.0).abs() < 1e-6));
        // O áudio cobre até 180 ms: o silêncio só volta depois.
        at(170);
        assert!(frames(&mut port).is_empty(), "o áudio adiou o silêncio");
        at(180);
        let after = frames(&mut port);
        assert!(after.len() == 1 && silent(&after), "o silêncio volta no fim do áudio");
    }

    #[test]
    fn line_audio_from_before_the_media_connects_is_dropped() {
        let (heard, _spoken, _now, mut port) = port();
        for chunk in tone(200.0, LINE, 2_880).chunks(960) { heard.try_send(chunk.to_vec()).unwrap(); }
        port.connected();
        heard.try_send(vec![1_000; 960]).unwrap();
        let frames = frames(&mut port);
        assert_eq!(frames.len(), 3, "60 ms a 16 kHz são três quadros de 20 ms");
        let level = 1_000.0 / 32_768.0;
        assert!(frames.iter().flatten().all(|s| (s - level).abs() < 1e-6), "só o áudio de depois da conexão vai à OpenAI");
    }

    #[test]
    fn the_line_that_hung_up_closes_the_port() {
        let (heard, _spoken, _now, mut port) = port();
        drop(heard);
        frames(&mut port);
        assert!(port.closed());
    }
}
