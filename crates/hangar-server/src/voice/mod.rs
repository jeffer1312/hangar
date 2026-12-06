//! Voz ao vivo: organizador, chamada e controlador vivem em `hangar-voice`; aqui ficam o hub e as rotas.
pub use hangar_voice::*;

pub mod hub;
pub mod routes;
