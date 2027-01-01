//! Chamada WebRTC direto com a OpenAI: o app-server só troca o SDP; o áudio não passa por ele. O par é o do
//! `hangar-webrtc`, comum ao servidor; aqui ficam o microfone e o alto-falante do aparelho.
use crate::voice::{log, audio::{Audio, AudioError, FRAME, SpeechPause}};
use std::sync::{Arc, atomic::AtomicBool};

pub use hangar_webrtc::{Offer, RtcError, RtcEvent, offer, offer_anywhere};

fn audio_error(error: AudioError) -> RtcError {
    match error { AudioError::Microphone => RtcError::Microphone, AudioError::Speaker => RtcError::Speaker }
}

/// O som do aparelho na ponta do par, com a pausa da fala e o aviso de conectado.
struct Device { audio: Audio, pause: Arc<SpeechPause>, announce: bool }

impl hangar_webrtc::Port for Device {
    fn next_frame(&mut self) -> Option<[f32; FRAME]> { self.audio.next_frame() }
    fn play(&mut self, samples: &[f32]) { self.audio.play(samples); }
    fn refill(&mut self) { self.audio.refill(); }
    fn connected(&mut self) {
        self.audio.reset();
        if self.announce { self.audio.announce_connected(); }
    }
    fn failed(&self) -> Option<RtcError> { self.audio.failed().map(audio_error) }
    fn take_reconnect(&mut self) -> bool { self.pause.take_reconnect() }
    fn levels(&self) -> (f32, f32) { self.audio.levels() }
    fn summary(&mut self) -> String {
        let audio = &self.audio;
        let flow = audio.take_flow();
        let (held_ms, hold_dropped) = audio.take_hold();
        format!(" raw_in_peak={:.4} capture_queue={} playback_queue={} underruns={} speech_underruns={} prime_ms={} flow_in={} flow_played={} flow_dropped={} out_frames={} held_ms={held_ms} hold_dropped={hold_dropped}",
            audio.take_raw_peak(), audio.capture_len(), audio.playback_len(), audio.take_underruns(), audio.take_speech_underruns(),
            audio.prime_ms(), flow[0], flow[1], flow[2], flow[3])
    }
    fn keep_unplayed(&mut self) { self.audio.keep_unplayed(); }
}

pub fn run(offer: Offer, answer: String, muted: Arc<AtomicBool>, pause: Arc<SpeechPause>, announce: bool, events: async_channel::Sender<RtcEvent>,
    stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    let open = move || Audio::start(muted, pause.clone()).map(|audio| Device { audio, pause, announce }).map_err(audio_error);
    hangar_webrtc::run(offer, answer, open, events, stop, |text| log(text))
}
