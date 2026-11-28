//! Política de repetição da recusa transitória de um escopo systemd.
use std::time::Duration;

/// Recusa do systemd ao criar um escopo logo depois de outro ("Failed to start transient scope unit:
/// Unit run-….scope not found"). Só ela se repete, com estas esperas; qualquer outra falha responde na hora.
pub const SCOPE_RETRY: [Duration; 3] = [Duration::from_millis(200), Duration::from_millis(400), Duration::from_millis(800)];
pub const SCOPE_UNIT_MISSING: &str = "systemd_scope_unit_missing";

/// A recusa vem de escopos criados ao mesmo tempo: quem foi recusado junto não pode repetir junto.
/// Espera entre a base e o dobro dela.
pub fn scope_wait(base: Duration) -> Duration {
    let spread = u64::from_str_radix(&hangar_core::ids::random_hex(2), 16).unwrap_or(0);
    base + base.mul_f64(spread as f64 / 65536.0)
}

pub fn scope_unit_missing(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().find(|line| line.contains("transient scope unit") && line.contains("not found"))?;
    Some(line.chars().take(200).collect())
}
