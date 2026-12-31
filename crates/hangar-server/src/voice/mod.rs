//! Voz ao vivo: organizador, chamada e controlador vivem em `hangar-voice`; aqui ficam o hub, as rotas e o `agy` da voz do Google.
pub use hangar_voice::{
    assistant, call, computer, controller, jev, machines, memory, observe, organizer, plan, protocol, rpc,
    rules, settings, transcript, usage,
};
pub(crate) use hangar_voice::log;

pub(crate) mod assistant_kit;
pub(crate) mod google;
pub mod hub;
pub mod routes;
