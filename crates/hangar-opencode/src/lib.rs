//! OpenCode no Hangar: serviço local, API, eventos e espelho da conversa. O servidor só liga estas peças.
#![deny(unsafe_code)]

pub mod client;
pub mod config;
pub mod events;
pub mod mirror;
pub mod modes;
pub mod service;
