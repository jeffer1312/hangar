//! Motor do terminal real, com restauração de tamanho e ciclo de vida do cliente do multiplexador.
use std::{ffi::OsString, path::PathBuf, time::Duration};

#[cfg(all(test, windows))]
#[path = "conpty_tests.rs"]
mod conpty;
pub mod console;
pub mod pty;
pub mod resolve;

#[derive(Clone)]
pub struct TermConfig {
    pub program: OsString,
    pub socket: Option<PathBuf>,
    /// Ping e prazo do pong: os 20 s / 20 s do uvicorn. Sem isso, o celular que perdeu a rede
    /// segura o painel e o tamanho da janela.
    pub ping_every: Duration,
    pub ping_timeout: Duration,
    /// Teto de painéis vivos, contando os que ainda desmontam (as threads deles).
    pub max_panels: usize,
    pub mux_timeout: Duration,
}

impl Default for TermConfig {
    fn default() -> Self {
        Self {
            program: "tmux".into(),
            socket: None,
            ping_every: Duration::from_secs(20),
            ping_timeout: Duration::from_secs(20),
            max_panels: 64,
            mux_timeout: Duration::from_secs(5),
        }
    }
}
