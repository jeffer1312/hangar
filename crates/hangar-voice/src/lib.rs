//! Voz ao vivo: organizador, chamada, controlador, ferramentas e memória da voz.
#[cfg(test)]
pub(crate) mod test_support;

pub mod assistant;
pub mod call;
pub mod claims;
pub mod computer;
pub mod controller;
pub mod google;
pub mod jev;
pub mod line;
pub mod machines;
pub mod memory;
pub mod observe;
pub mod organizer;
pub mod plan;
pub mod protocol;
pub mod rpc;
pub mod rules;
pub mod settings;
pub mod transcript;
pub mod usage;

/// Diário da voz. Nunca recebe fala, transcrição, texto de pedido nem argumentos de ferramenta.
pub fn log(text: impl AsRef<str>) {
    tracing::info!(target: "voice", "{}", text.as_ref());
}
