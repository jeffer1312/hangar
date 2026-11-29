//! Identificador, token aleatório e resumo SHA-256 de credencial.
use base64::Engine;
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};

pub fn hash(token: &[u8]) -> String {
    digest::digest(&digest::SHA256, token)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn random(n: usize) -> Vec<u8> {
    let mut bytes = vec![0; n];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("gerador aleatório do sistema");
    bytes
}
pub fn token() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random(32))
}
pub fn id() -> String {
    random(8).iter().map(|b| format!("{b:02x}")).collect()
}

/// Conta pontos de código como o Python: o surrogate guardado pelo codec vale um só.
pub fn mask_token(value: &str) -> String {
    use crate::orq_codec::codec;
    let length = codec::string_length(value);
    if length <= 8 {
        "•".repeat(length)
    } else {
        let head = codec::truncate_string(value, 4);
        let tail = &value[codec::truncate_string(value, length - 4).len()..];
        format!("{head}{}{tail}", "•".repeat(8))
    }
}
