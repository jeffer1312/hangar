//! Identificadores e impressões digitais.

pub fn random_hex(bytes: usize) -> String {
    use ring::rand::SecureRandom;
    let mut buffer = vec![0u8; bytes];
    ring::rand::SystemRandom::new().fill(&mut buffer).expect("fonte de aleatoriedade do sistema");
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// UUID v4 de 16 bytes aleatórios em hexadecimal.
pub fn uuid4(hex: &str) -> String {
    let mut h: Vec<char> = hex.chars().take(32).collect();
    h[12] = '4';
    h[16] = ['8', '9', 'a', 'b'][h[16].to_digit(16).unwrap_or(0) as usize % 4];
    let s: String = h.into_iter().collect();
    format!("{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
}

/// Nome de sessão do Hangar: 1 a 64 bytes de `[A-Za-z0-9._-]`.
pub fn valid_session_name(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// Identidade textual de configuração: letra minúscula inicial, seguida de letras, números ou hífen.
pub fn valid_slug(value: &str, max: usize) -> bool {
    let mut bytes = value.bytes();
    value.len() <= max && bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Identificador de conta ou servidor: até 32 bytes, com letra minúscula ou número inicial.
pub fn valid_config_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && (name.as_bytes()[0].is_ascii_lowercase() || name.as_bytes()[0].is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Impressão digital em hexadecimal minúsculo.
pub fn sha256_hex(raw: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, raw)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `share_life.session_life` sem a parte de transferência (vem dos fatos): a chave do sidecar
/// vence; sem ela, o nascimento do terminal.
pub fn session_life(key: Option<&str>, birth: Option<u64>) -> Option<String> {
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        return Some(format!("k:{key}"));
    }
    birth.filter(|b| *b > 0).map(|b| format!("t:{b}"))
}
