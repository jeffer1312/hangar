//! Motor do navegador no Linux: Chromium sem janela, um alvo por sessão, CDP por pipe (sem porta de depuração).
//! Mesmo motor e mesmo CDP do WebView2 do Windows: o controlador do hangar-preview e o repasse da tela remota servem
//! aos dois sistemas.
pub mod carry;
mod engine;
mod fluid;
mod launch;
pub mod pipe;
pub mod proxy;
mod texture;

pub use fluid::install as install_fluid;
pub use engine::{Engine, POPUP_GONE, Wake, Warm};
