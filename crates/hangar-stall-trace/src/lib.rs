//! Testemunha do aviso ao systemd: quando ele atrasa, uma thread fora do runtime grava em que ponto do
//! servidor a execução está. Só endereços do próprio binário e o estado da thread saem daqui; o aviso e o
//! prazo do systemd não mudam.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod watch;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub use watch::{Beat, watch};

/// Fora do Linux com a glibc não há systemd ou não há como ler a pilha: nada é vigiado.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub struct Beat;
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
impl Beat {
    pub fn sent(&self) {}
}
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn watch(_every: std::time::Duration) -> std::sync::Arc<Beat> {
    std::sync::Arc::new(Beat)
}
