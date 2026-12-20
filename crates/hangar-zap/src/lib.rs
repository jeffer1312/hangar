//! Cliente do `zap serve` de uma conta de agente: o transporte local (socket Unix; no Windows, a
//! porta de `127.0.0.1` aberta pela chave do arquivo de endereço), as rotas que o Hangar usa e o
//! ouvinte que transforma os eventos do zap em pedidos da fila do agente.
//!
//! O evento do zap só acorda o Hangar: o que atender vem sempre de `/agente/pendentes`, relido
//! desde o começo a cada evento e a cada conexão nova.

mod client;
mod events;
mod listener;
mod transport;
mod types;

pub use client::{EventStream, ZapClient, ZapError};
pub use listener::{Backoff, ListenerOptions, Pause, ZapListener, new_gateway};
pub use transport::Endpoint;
pub use types::{
    AgentAccount, AgentRequest, ChatMessage, Connection, Outcome, PairingCode, PairingState, Profile, Reaction,
    SentMessage, Status, Vote, ZapEvent,
};
