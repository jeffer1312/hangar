//! A senha entra no pedido e sai da resposta.
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use memchr::memmem;
use zeroize::Zeroizing;

/// `None` quando não há o que trocar.
pub(crate) fn replace(text: &[u8], from: &[u8], to: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::new());
    let mut done = 0;
    for at in memmem::find_iter(text, from) {
        out.extend_from_slice(&text[done..at]);
        out.extend_from_slice(to);
        done = at + from.len();
    }
    if done == 0 { return None; }
    out.extend_from_slice(&text[done..]);
    Some(out)
}

/// Cabeçalhos que não autenticam e que o site costuma repassar, registrar ou guardar com o conteúdo.
const NEVER: &[&str] = &["cookie", "host", "forwarded", "via", "referer", "origin", "user-agent", "title", "subject", "link"];

fn never(name: &str) -> bool {
    NEVER.contains(&name) || name.starts_with("x-forwarded-") || name.starts_with("content-") || name.contains("-meta-")
}

/// O cabeçalho com a senha no lugar do valor provisório; `None` quando ele não a leva.
pub(crate) fn inject(name: &str, value: &[u8], placeholder: &str, secret: &str) -> Option<Zeroizing<Vec<u8>>> {
    if never(name) { return None; }
    if let Some(found) = replace(value, placeholder.as_bytes(), secret.as_bytes()) { return Some(found); }
    // `Basic base64(usuário:senha)`: o git, o npm e o docker mandam assim.
    let (scheme, encoded) = value.split_at_checked(6)?;
    if name != "authorization" || !scheme.eq_ignore_ascii_case(b"basic ") { return None; }
    let decoded = Zeroizing::new(STANDARD.decode(encoded.trim_ascii()).ok()?);
    let real = replace(&decoded, placeholder.as_bytes(), secret.as_bytes())?;
    Some(Zeroizing::new([b"Basic ", STANDARD.encode(&*real).as_bytes()].concat()))
}

/// Troca a senha pelo valor provisório num corpo que chega aos pedaços. Só segura o fim de um pedaço que pode ser o começo
/// da senha: resposta em fluxo continua chegando na hora.
pub(crate) struct Scrubber { secret: Zeroizing<Vec<u8>>, placeholder: Vec<u8>, held: Zeroizing<Vec<u8>> }

impl Scrubber {
    pub(crate) fn new(secret: &str, placeholder: &str) -> Self {
        Self { secret: Zeroizing::new(secret.as_bytes().to_vec()), placeholder: placeholder.as_bytes().to_vec(), held: Zeroizing::default() }
    }

    pub(crate) fn push(&mut self, chunk: &[u8]) -> Bytes {
        let mut text = std::mem::take(&mut self.held);
        text.extend_from_slice(chunk);
        let mut text = replace(&text, &self.secret, &self.placeholder).unwrap_or(text);
        let longest = (self.secret.len() - 1).min(text.len());
        let keep = (1..=longest).rev().find(|n| self.secret.starts_with(&text[text.len() - n..])).unwrap_or(0);
        let sure = text.len() - keep;
        self.held = Zeroizing::new(text.split_off(sure));
        Bytes::copy_from_slice(&text)
    }

    pub(crate) fn finish(&mut self) -> Bytes { Bytes::copy_from_slice(&std::mem::take(&mut self.held)) }
}
