//! O token da ponte do plugin, derivado do segredo do dono: quem lança a sessão o põe no ambiente dela.

/// O token da ponte só do nome, igual ao `plugin_bridge.mint(nome)` do Python: HMAC-SHA256 do token do
/// dono (ou "hangar", sem token) sobre `plugin:<nome>`, em 32 dígitos hexadecimais. É o dos processos
/// lançados antes da chave.
pub fn mint(secret: &str, name: &str) -> String {
    hmac_hex(secret, &format!("plugin:{name}"))
}

/// O token da ponte de um processo, igual ao `plugin_bridge.mint(nome, chave)` do Python:
/// `<chave>.<HMAC de plugin:<nome>:<chave>>`. A chave é a da sessão no Rust (`target.key`, ou a do
/// ambiente do processo com terminal): a ponte acha a sessão por ela, e o nome entra só na conferência.
pub fn mint_keyed(secret: &str, name: &str, key: &str) -> String {
    format!("{key}.{}", hmac_hex(secret, &format!("plugin:{name}:{key}")))
}

fn hmac_hex(secret: &str, message: &str) -> String {
    let secret = if secret.is_empty() { "hangar" } else { secret };
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    ring::hmac::sign(&key, message.as_bytes()).as_ref()[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A chave desta máquina na ponte, que o `plugin.json` publica.
pub fn machine_key(secret: &str) -> String { hmac_hex(secret, "plugin:machine") }
