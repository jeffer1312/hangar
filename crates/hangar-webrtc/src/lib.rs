//! O par WebRTC com o realtime da OpenAI, comum ao aparelho (desktop nativo, com microfone e alto-falante) e ao
//! servidor (a ligação do número de agente, em PCM). O `codex app-server` só troca o SDP. Na voz do Google o servidor
//! responde a oferta do aparelho.
mod pcm;
mod peer;
mod resample;
mod stun;

pub use pcm::{PcmPort, PortClock};
pub use peer::{Answer, Offer, Port, RtcError, RtcEvent, answer, has_public_address, local_ip_to, offer, offer_on, offer_to, offered_ips, route_ip, run, run_answer};
pub use resample::Resampler;

/// A taxa do Opus no realtime.
pub const RATE: u32 = 48_000;
/// Um quadro do Opus: 20 ms a 48 kHz.
pub const FRAME: usize = 960;
