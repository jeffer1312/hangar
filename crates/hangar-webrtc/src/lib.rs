//! O par WebRTC com o realtime da OpenAI, comum ao aparelho (desktop nativo, com microfone e alto-falante) e ao
//! servidor (a ligação do número de agente, em PCM). O `codex app-server` só troca o SDP.
mod pcm;
mod peer;
mod resample;

pub use pcm::{PcmPort, PortClock};
pub use peer::{Offer, Port, RtcError, RtcEvent, offer, offer_on, run};
pub use resample::Resampler;

/// A taxa do Opus no realtime.
pub const RATE: u32 = 48_000;
/// Um quadro do Opus: 20 ms a 48 kHz.
pub const FRAME: usize = 960;
