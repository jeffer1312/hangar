//! O valor provisório: sorteado a cada comando, com a cara de um token do mesmo serviço.
use std::io;

const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
/// Menos que isso casaria com texto comum.
const MIN_RANDOM: usize = 16;
/// Começos públicos de token, que programas conferem antes de usar. O mais longo antes.
const PREFIXES: &[&str] = &["sk-ant-api03-", "github_pat_", "sk-proj-", "sk-or-v1-", "sk_live_", "sk_test_", "rk_live_", "rk_test_", "sk-ant-", "glpat-",
    "dop_v1_", "xoxb-", "xoxp-", "xapp-", "npm_", "ghp_", "gho_", "ghs_", "ghu_", "hf_", "sk-", "SG."];

pub(crate) fn random(len: usize) -> io::Result<String> {
    let mut raw = vec![0u8; len];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw).map_err(|_| io::Error::other("sem número aleatório"))?;
    Ok(raw.iter().map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()])).collect())
}

/// Do tamanho da senha quando dá: a resposta limpa não muda de tamanho, e quem confere o formato aceita.
pub(crate) fn make(secret: &str) -> io::Result<String> {
    let prefix = PREFIXES.iter().find(|p| secret.starts_with(**p)).copied().unwrap_or("");
    Ok(format!("{prefix}{}", random((secret.len() - prefix.len()).max(MIN_RANDOM))?))
}
