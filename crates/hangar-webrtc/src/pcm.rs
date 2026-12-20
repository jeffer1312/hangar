//! A ponta do servidor: o PCM s16 mono de uma ligação, na taxa dela, de e para os 48 kHz do Opus.
use crate::{FRAME, Port, RATE, Resampler};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};

/// O que chega por `heard` vai à OpenAI; o que ela fala sai por `speak`, na taxa da ligação.
pub struct PcmPort<S: FnMut(&[i16])> { heard: Receiver<Vec<i16>>, speak: S, up: Resampler, down: Resampler, pending: Vec<f32>, closed: bool }

impl<S: FnMut(&[i16])> PcmPort<S> {
    pub fn new(rate: u32, heard: Receiver<Vec<i16>>, speak: S) -> Self {
        Self { heard, speak, up: Resampler::new(rate, RATE), down: Resampler::new(RATE, rate), pending: Vec::new(), closed: false }
    }
}

impl<S: FnMut(&[i16])> Port for PcmPort<S> {
    fn next_frame(&mut self) -> Option<[f32; FRAME]> {
        loop {
            if self.pending.len() >= FRAME {
                let mut frame = [0f32; FRAME];
                frame.copy_from_slice(&self.pending[..FRAME]);
                self.pending.drain(..FRAME);
                return Some(frame);
            }
            match self.heard.try_recv() {
                Ok(pcm) => {
                    let samples: Vec<f32> = pcm.iter().map(|s| f32::from(*s) / 32_768.0).collect();
                    self.up.push(&samples, &mut self.pending);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => { self.closed = true; return None; }
            }
        }
    }

    fn play(&mut self, samples: &[f32]) {
        let mut out = Vec::with_capacity(samples.len());
        self.down.push(samples, &mut out);
        let pcm: Vec<i16> = out.iter().map(|s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16).collect();
        if !pcm.is_empty() { (self.speak)(&pcm); }
    }

    // Como o aparelho, que limpa o microfone ao conectar: o que se juntou antes é velho.
    fn connected(&mut self) {
        while self.heard.try_recv().is_ok() {}
        self.pending.clear();
    }

    fn closed(&self) -> bool { self.closed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const LINE: u32 = 16_000;
    const AMPLITUDE: f32 = 10_000.0;

    /// 200 Hz a 16 kHz, pela fórmula: o sinal que a ligação manda.
    fn tone(n: usize) -> i16 { (AMPLITUDE * (std::f32::consts::TAU * 200.0 * n as f32 / LINE as f32).sin()).round() as i16 }

    fn port() -> (tokio::sync::mpsc::Sender<Vec<i16>>, Arc<Mutex<Vec<i16>>>, PcmPort<impl FnMut(&[i16])>) {
        let (heard_tx, heard) = tokio::sync::mpsc::channel(64);
        let spoken = Arc::new(Mutex::new(Vec::new()));
        let sink = spoken.clone();
        (heard_tx, spoken, PcmPort::new(LINE, heard, move |pcm: &[i16]| sink.lock().unwrap().extend_from_slice(pcm)))
    }

    #[test]
    fn line_audio_through_48_khz_and_back_keeps_its_place_and_length() {
        let (heard, spoken, mut port) = port();
        let sent: Vec<i16> = (0..16_000).map(tone).collect();
        for frame in sent.chunks(960) { heard.try_send(frame.to_vec()).unwrap(); }
        drop(heard);
        // O que vai à OpenAI volta como se ela repetisse: 16 kHz -> 48 kHz -> 16 kHz.
        while let Some(frame) = port.next_frame() { port.play(&frame); }
        assert!(port.closed(), "a ligação que fechou fecha o par");
        let back = spoken.lock().unwrap().clone();
        assert!((back.len() as i64 - sent.len() as i64).abs() <= 320, "1 s volta como 1 s, menos no máximo um quadro na ponta: {}", back.len());
        // A interpolação atrasa no máximo uma amostra (62,5 µs); mais que isso é áudio fora do lugar.
        let worst = |lag: usize| sent.iter().zip(&back[lag..]).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap_or(i32::MAX);
        let best = (0..=1).map(worst).min().unwrap();
        assert!(best <= (AMPLITUDE * 0.05) as i32, "diferença de {best} com o original");
    }

    #[test]
    fn line_audio_from_before_the_media_connects_is_dropped() {
        let (heard, _spoken, mut port) = port();
        for frame in (0..2_880).map(tone).collect::<Vec<_>>().chunks(960) { heard.try_send(frame.to_vec()).unwrap(); }
        port.connected();
        heard.try_send(vec![1_000; 960]).unwrap();
        let frames: Vec<_> = std::iter::from_fn(|| port.next_frame()).collect();
        assert_eq!(frames.len(), 3, "60 ms a 16 kHz são três quadros de 20 ms a 48 kHz");
        let level = 1_000.0 / 32_768.0;
        assert!(frames.iter().flatten().all(|s| (s - level).abs() < 1e-6), "só o áudio de depois da conexão vai à OpenAI");
    }
}
