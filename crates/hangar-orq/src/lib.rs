//! Leitores da orquestração (execuções, plano, estado, papéis, triagem) e o espaço das provas.
//! O servidor os reexporta; a CLI do orq lê pelas mesmas funções.
use hangar_core::orq_codec::codec;

mod common;

pub mod cli;
pub mod identity;
pub mod markdown;
pub mod plan;
pub mod roles;
pub mod runs;
pub mod state;
pub mod storage;
pub mod triage;

pub use common::*;
