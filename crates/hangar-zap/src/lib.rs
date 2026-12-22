//! Cliente do `zap serve` de uma conta de agente: o transporte local (socket Unix; no Windows, a
//! porta de `127.0.0.1` aberta pela chave do arquivo de endereço), as rotas que o Hangar usa e o
//! ouvinte que transforma os eventos do zap em pedidos da fila do agente.
//!
//! O evento do zap só acorda o Hangar: o que atender vem sempre de `/agente/pendentes`, relido
//! desde o começo a cada evento que pode mudar a fila (mensagem, conversa, recarregar) e a cada
//! conexão nova.

mod call;
mod client;
mod events;
mod http;
pub mod install;
mod listener;
pub mod release;
mod transport;
mod types;
mod voice;

pub use call::{CallBridgeOptions, FRAME_DURATION, FrameClock, ZapCallBridge, real_time_clock};
pub use client::{EventStream, ZapClient, ZapError};
pub use http::{AssistantHere, LiveCall, LiveVoice, ZapManager, router};
pub use install::{LocalAgent, local_agent};
pub use listener::{Backoff, ListenerOptions, Pause, ZapListener, new_gateway, real_pause};
pub use transport::Endpoint;
pub use types::{
    AgentAccount, AgentOccurrence, AgentRequest, AgentState, ChatMessage, Connection, Contact, Outcome, OwnerCall, OwnerCallResult, PairingCode,
    PairingState, Profile, Reaction, SentMessage, Speaker, Status, TranscriptLine, Vote, ZapEvent,
};
pub use voice::{
    CallDirection, CallEnd, CallLine, CallMode, CallStart, FRAME_SAMPLES, MAX_QUEUED_FRAMES, SAMPLE_RATE, Speech, VoiceEngine,
};
