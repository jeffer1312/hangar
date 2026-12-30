//! Catálogo persistente de servidores pares e lista compartilhada dos aplicativos.
#![forbid(unsafe_code)]

mod classify;
mod error;
mod store;

pub mod client;

pub use classify::classify;
pub use error::Error;
pub use store::{
    Book, OldRoute, Store, clean_temporary, is_device_entry, list, lock, mask_app_tokens,
    valid_device, valid_id,
};

/// A resposta de `/api/peers/prova`: quem assina conhece `token`. `host`: só na prova de aparelho, que é pública.
pub fn proof(token: &str, challenge: &str, id: &str, host: Option<&str>) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, token.as_bytes());
    let signed = match host { Some(host) => format!("{challenge}|{id}|{host}"), None => format!("{challenge}|{id}") };
    ring::hmac::sign(&key, signed.as_bytes()).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}
