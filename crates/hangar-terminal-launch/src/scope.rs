//! Política de repetição da recusa transitória de um escopo systemd e o espaço livre que a explica.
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

/// Livre, em MiB, no sistema de arquivos de `dir`; `None` quando o `statvfs` falha (pasta ausente) ou não há limite.
#[cfg(target_os = "linux")]
#[allow(unsafe_code, clippy::unnecessary_cast)] // os campos do `statvfs` mudam de largura entre sistemas
pub fn free_mib(dir: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: caminho terminado em zero e destino do tamanho do `statvfs`, preenchido quando volta 0.
    while unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted { return None; }
    }
    // SAFETY: a chamada acima devolveu 0.
    let stat = unsafe { stat.assume_init() };
    // Sem limite de tamanho (ramfs, tmpfs `size=0`), o total e o livre vêm zerados: não é cheio.
    if stat.f_blocks == 0 { return None; }
    Some((stat.f_frsize as u64).saturating_mul(stat.f_bavail as u64) >> 20)
}

#[cfg(not(target_os = "linux"))]
pub fn free_mib(_dir: &std::path::Path) -> Option<u64> { None }

/// Valor do campo `runtime_dir_livre_mb` dos avisos de escopo recusado: o `XDG_RUNTIME_DIR` é o tmpfs
/// onde o systemd do usuário grava as units, e cheio ele recusa o escopo com "Unit … not found".
/// Só o número, nunca o caminho; `nao_lido` sem a variável ou com o `statvfs` falhando.
pub fn runtime_dir_free() -> String {
    runtime_dir_free_mib().map_or_else(|| "nao_lido".to_owned(), |mb| mb.to_string())
}

/// Começa pela causa: o chat da web corta o detalhe em 80 caracteres.
const RUNTIME_DIR_FULL: &str = "sem espaço em XDG_RUNTIME_DIR (em geral /run/user/<uid>): libere espaço nessa pasta e tente de novo; \
    com ela cheia, o systemd não cria processo";

/// A causa a mostrar quando sobra menos de 1 MiB no `XDG_RUNTIME_DIR`. Não lido não conta como cheio: seria chute.
pub fn runtime_dir_full() -> Option<&'static str> { (runtime_dir_free_mib() == Some(0)).then_some(RUNTIME_DIR_FULL) }

fn runtime_dir_free_mib() -> Option<u64> { free_mib(std::env::var_os("XDG_RUNTIME_DIR")?.as_ref()) }

pub fn scope_unit_missing(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().find(|line| line.contains("transient scope unit") && line.contains("not found"))?;
    Some(line.chars().take(200).collect())
}
